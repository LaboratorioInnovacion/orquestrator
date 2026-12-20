#!/usr/bin/python3 -I
"""Daily bulletin and sequential checks for an explicit SSH inventory."""
import datetime
import json
import os
import re
import subprocess
import sys
import tempfile
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path('/etc/orquestrator-vps')
REPORT = Path('/var/lib/orquestrator-vps/latest.json')
FEEDS = ['https://ubuntu.com/security/notices/rss.xml', 'https://discourse.ubuntu.com/latest.rss']


def bulletin(url):
    with urllib.request.urlopen(url, timeout=20) as response:
        if urlparse(response.url).scheme != 'https':
            raise ValueError('insecure redirect')
        data = response.read(2_000_001)
    if len(data) > 2_000_000 or b'<!DOCTYPE' in data.upper():
        raise ValueError('invalid feed')
    items = ET.fromstring(data).findall('./channel/item')
    if not items:
        raise ValueError('empty feed')
    return [dict(title=(item.findtext('title') or '')[:250],
                 date=(item.findtext('pubDate') or '')[:80]) for item in items[:10]]


def validate(hosts):
    if not isinstance(hosts, dict) or not hosts or len(hosts) > 100:
        raise ValueError('invalid inventory')
    for name, mode in hosts.items():
        if not re.fullmatch('[a-zA-Z0-9][a-zA-Z0-9_-]{0,62}', name) or mode not in ('check', 'patch'):
            raise ValueError('invalid host or policy')
    return hosts


def run_node(name, mode):
    args = (['/usr/bin/sudo', '-n', '/usr/local/sbin/orquestrator-node', mode] if name == 'local' else
            ['/usr/bin/ssh', '-F', str(ROOT / 'ssh_config'), '-oBatchMode=yes',
             '-oStrictHostKeyChecking=yes', '-oConnectTimeout=15', '-oClearAllForwardings=yes',
             '-oForwardAgent=no', '-oRequestTTY=no', name, mode])
    out = subprocess.run(args, timeout=1800, check=True, capture_output=True, stdin=subprocess.DEVNULL)
    report = json.loads(out.stdout)
    if report['mode'] != mode or not isinstance(report['pending'], list):
        raise ValueError('invalid report')
    return report


def collect(hosts):
    report = dict(startedAt=datetime.datetime.now(datetime.timezone.utc).isoformat(), hosts={}, feeds={})
    for url in FEEDS:
        try:
            report['feeds'][url] = dict(items=bulletin(url))
        except Exception:
            report['feeds'][url] = dict(error='Fuente no disponible')
    suspended = False
    for name, policy in validate(hosts).items():
        mode = 'check' if suspended else policy
        try:
            result = run_node(name, mode)
            report['hosts'][name] = dict(result=result, policy=policy)
            if mode == 'patch' and (result['pending'] or result['rebootRequired']):
                suspended = True
        except Exception:
            report['hosts'][name] = dict(policy=policy, error='Verificar conexión, permisos y registro de APT')
            suspended = True
    return report


def publish(report, target):
    with tempfile.NamedTemporaryFile('w', dir=target.parent, delete=False) as f:
        json.dump(report, f, ensure_ascii=False)
        os.fchmod(f.fileno(), 0o640)
    os.replace(f.name, target)


if __name__ == '__main__':
    report = collect(json.loads((ROOT / 'inventory.json').read_text()))
    publish(report, REPORT)
    for name, entry in report['hosts'].items():
        print(name, entry.get('error') or len(entry['result']['pending']))
    sys.exit(int(any('error' in e for group in ('hosts', 'feeds') for e in report[group].values())))
