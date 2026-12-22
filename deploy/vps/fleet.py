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


def ubuntu_notices(release):
    url = f'https://ubuntu.com/security/notices.json?release={release}&limit=50'
    with urllib.request.urlopen(url, timeout=20) as response:
        if urlparse(response.url).scheme != 'https':
            raise ValueError('insecure redirect')
        data = response.read(4_000_001)
    if len(data) > 4_000_000:
        raise ValueError('notice response too large')

    index = {}
    for notice in json.loads(data)['notices']:
        notice_id = notice['id']
        if notice.get('is_hidden') or not re.fullmatch(r'USN-[0-9]+-[0-9]+', notice_id):
            continue
        cves = sorted({cve for cve in notice.get('cves_ids', [])
                       if re.fullmatch(r'CVE-[0-9]{4}-[0-9]{4,}', cve)})
        for package in notice.get('release_packages', {}).get(release, []):
            if package.get('is_source') is not False or package.get('pocket') not in (None, '', 'security'):
                continue
            index.setdefault(package['name'], []).append(dict(
                id=notice_id, fixed=package['version'], cves=cves))
    return index


def match_notices(package, index, compare):
    name = package['package'].split(':', 1)[0]
    matches = {}
    for notice in index.get(name, []):
        fixed = notice['fixed']
        if compare(package['installed'], fixed) < 0 and compare(fixed, package['security']) <= 0:
            matches[notice['id']] = notice
    return list(matches.values())


def enrich_advisories(report):
    indexes = {}
    for entry in report['hosts'].values():
        result = entry.get('result')
        if not result or not result['pending']:
            continue
        release = result.get('release')
        if release not in ('jammy', 'noble'):
            result['advisoryStatus'] = 'unsupported'
            continue
        if release not in indexes:
            try:
                import apt_pkg
                apt_pkg.init()
                indexes[release] = (ubuntu_notices(release), apt_pkg.version_compare)
            except Exception:
                indexes[release] = None
        context = indexes[release]
        if context is None:
            result['advisoryStatus'] = 'unavailable'
            continue
        try:
            matches = [match_notices(package, *context) for package in result['pending']]
            for package, related in zip(result['pending'], matches):
                package['advisories'] = related
            result['advisoryStatus'] = 'recent'
        except (KeyError, TypeError, ValueError):
            result['advisoryStatus'] = 'unavailable'


def validate(hosts):
    if not isinstance(hosts, dict) or not hosts:
        raise ValueError('invalid inventory')
    for name, mode in hosts.items():
        if not re.fullmatch('[a-zA-Z0-9][a-zA-Z0-9_-]{0,62}', name) or mode not in ('check', 'patch', 'manual'):
            raise ValueError('invalid host or policy')
    return hosts


def run_node(name, mode, fingerprint=None):
    args = (['/usr/bin/sudo', '-n', '/usr/local/sbin/orquestrator-node', mode] if name == 'local' else
            ['/usr/bin/ssh', '-F', str(ROOT / 'ssh_config'), '-oBatchMode=yes',
             '-oStrictHostKeyChecking=yes', '-oConnectTimeout=15', '-oClearAllForwardings=yes',
             '-oForwardAgent=no', '-oRequestTTY=no', '-oServerAliveInterval=20',
             '-oServerAliveCountMax=3', name, mode])
    options = {'input': (fingerprint + '\n').encode()} if fingerprint is not None else {'stdin': subprocess.DEVNULL}
    timeout = None if mode == 'apply-reviewed' else 1800
    out = subprocess.run(args, timeout=timeout, check=True, capture_output=True, **options)
    report = json.loads(out.stdout)
    if mode in ('preview', 'apply-reviewed'):
        return report
    if report['mode'] != mode or not isinstance(report['pending'], list) or any(
            not isinstance(pkg, dict) or not all(isinstance(pkg.get(key), str)
                                                for key in ('package', 'installed', 'security'))
            for pkg in report['pending']):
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
        mode = 'check' if suspended or policy == 'manual' else policy
        try:
            result = run_node(name, mode)
            report['hosts'][name] = dict(result=result, policy=policy)
            if mode == 'patch' and (result['pending'] or result['rebootRequired']):
                suspended = True
        except Exception:
            report['hosts'][name] = dict(policy=policy, error='Verificar conexión, permisos y registro de APT')
            suspended = True
    enrich_advisories(report)
    return report


def publish(report, target):
    with tempfile.NamedTemporaryFile('w', dir=target.parent, delete=False) as f:
        json.dump(report, f, ensure_ascii=False)
        os.fchmod(f.fileno(), 0o640)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, target)
    directory = os.open(target.parent, os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


if __name__ == '__main__':
    report = collect(json.loads((ROOT / 'inventory.json').read_text()))
    publish(report, REPORT)
    for name, entry in report['hosts'].items():
        print(name, entry.get('error') or len(entry['result']['pending']))
    sys.exit(int(any('error' in e for group in ('hosts', 'feeds') for e in report[group].values())))
