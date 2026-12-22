#!/usr/bin/python3 -I
"""Local broker for previews and approvals. The web app reaches only this socket."""
import heapq
import json
import os
import re
import socketserver
import sys
import threading
import time
import uuid
from pathlib import Path

# Python isolated mode omits the script directory. Both executables are root-owned.
if __name__ == '__main__':
    sys.path.insert(0, '/usr/local/lib/orquestrator-vps')
from fleet import ROOT, publish, run_node, validate

JOBS = Path('/var/lib/orquestrator-vps-patches')
SOCKET = '/run/orquestrator-vps-patches/control.sock'
LEASE_SECONDS = 1800


class Jobs:
    def __init__(self, directory):
        self.directory = directory
        self.lock = threading.Lock()
        self.active = None
        for path in self.receipts():
            job = json.loads(path.read_text())
            if job['state'] in ('simulating', 'applying'):
                job['state'] = 'unknown' if job['state'] == 'applying' else 'failed'
                job['finishedAt'] = time.time()
                self.save(job)

    def receipts(self):
        return (path for path in self.directory.glob('*.json')
                if re.fullmatch('[a-f0-9]{32}', path.stem))

    def save(self, job):
        publish(job, self.directory / (job['id'] + '.json'))

    def policy(self):
        return validate(json.loads((ROOT / 'inventory.json').read_text()))

    def history(self, host, before=None, limit=20):
        if not isinstance(host, str) or host not in self.policy():
            raise ValueError('Servidor fuera del inventario')

        def key(job):
            return job['createdAt'], job['id']

        cursor = None
        if before is not None:
            previous = self.load(before)
            if previous['host'] != host:
                raise ValueError('Cursor de otro servidor')
            cursor = key(previous)
        receipts = (json.loads(path.read_text()) for path in self.receipts())
        jobs = heapq.nlargest(limit + 1, (job for job in receipts
                             if job['host'] == host and (cursor is None or key(job) < cursor)), key=key)
        summaries = [{field: job.get(field) for field in
                      ('id', 'state', 'createdAt', 'approvedAt', 'finishedAt')} for job in jobs[:limit]]
        return dict(jobs=summaries, nextBefore=jobs[limit - 1]['id'] if len(jobs) > limit else None)

    def submit(self, request):
        with self.lock:
            action = request.get('action')
            if action == 'status':
                return self.load(request.get('id'))
            if action == 'history':
                return self.history(request.get('host'), request.get('before'))
            if action == 'recent':
                page = self.history(request.get('host'), limit=1)
                return self.load(page['jobs'][0]['id']) if page['jobs'] else None
            if self.active is not None:
                raise ValueError('Hay otra operación de parches en curso')
            if action == 'preview':
                host = request.get('host')
                if self.policy().get(host) != 'manual':
                    raise ValueError('El servidor requiere política manual')
                job = dict(id=uuid.uuid4().hex, host=host, state='simulating', createdAt=time.time())
            elif action == 'approve':
                job = self.load(request.get('id'))
                if self.policy().get(job['host']) != 'manual':
                    raise ValueError('El servidor requiere política manual')
                if job['state'] != 'ready' or time.time() >= job['expiresAt']:
                    raise ValueError('La simulación ya se usó, venció o no es aplicable')
                latest = self.history(job['host'], limit=1)['jobs'][0]
                if latest['id'] != job['id']:
                    raise ValueError('Hay una simulación más reciente para este servidor')
                if request.get('fingerprint') != job['result']['fingerprint']:
                    raise ValueError('La aprobación no coincide con la simulación')
                job['state'] = 'applying'
                job['approvedAt'] = time.time()
                job.pop('finishedAt', None)
            else:
                raise ValueError('Operación desconocida')
            self.save(job)
            self.active = job['id']
            threading.Thread(target=self.execute, args=(job.copy(), action), daemon=True).start()
            return job

    def load(self, job_id):
        if not isinstance(job_id, str) or not re.fullmatch('[a-f0-9]{32}', job_id):
            raise ValueError('Identificador de operación inválido')
        try:
            return json.loads((self.directory / (job_id + '.json')).read_text())
        except FileNotFoundError:
            raise ValueError('Operación inexistente')

    def execute(self, job, action):
        apply = action == 'approve'
        try:
            if self.policy().get(job['host']) != 'manual':
                raise PermissionError('La política manual fue revocada')
            result = run_node(job['host'], 'apply-reviewed', job['result']['fingerprint']) if apply else run_node(job['host'], 'preview')
            allowed = ('applied', 'changed', 'disabled', 'blocked', 'unknown') if apply else ('ready', 'empty', 'blocked')
            if result['state'] not in allowed:
                raise ValueError('Respuesta del agente inválida')
            if result['state'] == 'ready' and not re.fullmatch('[a-f0-9]{64}', result['fingerprint']):
                raise ValueError('Huella de simulación inválida')
            if apply:
                job['verification'] = result
            else:
                job['result'] = result
                job['expiresAt'] = time.time() + LEASE_SECONDS
            job['state'] = result['state']
        except Exception as error:
            print(f"patch job {job['id']} {action}: {type(error).__name__}", file=sys.stderr, flush=True)
            job['state'] = 'unknown' if apply else 'failed'
        finally:
            job['finishedAt'] = time.time()
            with self.lock:
                self.save(job)
                self.active = None


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(3)
        try:
            message = self.rfile.readline(4097)
            if not message.endswith(b'\n') or len(message) > 4096:
                raise ValueError('Solicitud inválida')
            request = json.loads(message)
            if not isinstance(request, dict):
                raise ValueError('Solicitud inválida')
            data = self.server.jobs.submit(request)
            result = dict(history=data) if request.get('action') == 'history' else dict(job=data)
        except (TypeError, ValueError) as error:
            result = dict(error=str(error))
        except (OSError, KeyError):
            result = dict(error='No se pudo consultar el agente')
        self.wfile.write(json.dumps(result).encode() + b'\n')


if __name__ == '__main__':
    os.umask(0o007)
    # RuntimeDirectory is created by systemd. A directory bind mount survives socket recreation.
    Path(SOCKET).unlink(missing_ok=True)
    with socketserver.UnixStreamServer(SOCKET, Handler) as server:
        server.jobs = Jobs(JOBS)
        server.serve_forever()
