#!/usr/bin/python3 -I
"""Fixed, host-local security maintenance entry point. Install root-owned."""
import fcntl
import hashlib
import json
import os
import platform
import subprocess
import sys
from pathlib import Path

ROOT = Path('/etc/orquestrator-vps')


def inventory(codename, cache=None):
    import apt
    import apt_pkg
    if cache is None:
        cache = apt.Cache()
    result = []
    for pkg in cache:
        if not pkg.is_installed:
            continue
        for ver in pkg.versions:
            if apt_pkg.version_compare(ver.version, pkg.installed.version) <= 0:
                continue
            if any(o.trusted and o.origin == 'Ubuntu' and o.archive == codename + '-security'
                   for o in ver.origins):
                result.append(dict(package=pkg.fullname, installed=pkg.installed.version,
                                   security=ver.version, held=pkg._pkg.selected_state == apt_pkg.SELSTATE_HOLD))
                break
    return result


def command(args, env):
    subprocess.run(args, env=env, check=True, stdin=subprocess.DEVNULL,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def reviewed_plan(codename, expected=None):
    import apt
    import apt_pkg
    from apt.progress.base import AcquireProgress, InstallProgress

    # Hold APT's package lock while selecting, comparing and committing the changes.
    with apt_pkg.SystemLock():
        cache = apt.Cache()
        pending = inventory(codename, cache)
        candidates = {entry['package']: entry for entry in pending if not entry['held']}
        for name, entry in sorted(candidates.items()):
            package = cache[name]
            package.candidate = package.versions[entry['security']]
            package.mark_install(auto_fix=False, auto_inst=False, from_user=False)
        changes = cache.get_changes()
        # Manual approvals are for upgrades of installed packages only.
        if cache.broken_count or len(changes) != len(candidates) or any(
            not package.is_installed or not package.marked_upgrade or package.marked_delete
            or package.fullname not in candidates
            or package.candidate.version != candidates[package.fullname]['security']
            for package in changes
        ):
            return dict(state='blocked', packages=[], pending=pending)
        packages = [candidates[name] for name in sorted(candidates)]
        identity = Path('/etc/machine-id').read_text().strip()
        if not identity:
            raise RuntimeError('machine identity unavailable')
        payload = json.dumps([identity, codename, packages], sort_keys=True).encode()
        fingerprint = hashlib.sha256(payload).hexdigest()
        result = dict(state='ready' if packages else 'empty', fingerprint=fingerprint,
                      packages=packages, pending=pending)
        if expected is None:
            return result
        if expected != fingerprint or not packages:
            return dict(result, state='changed')
        if not (ROOT / 'allow-security-updates').is_file():
            return dict(result, state='disabled')
        os.environ['DEBIAN_FRONTEND'] = 'noninteractive'
        apt_pkg.config.set('Dpkg::Options::', '--force-confold')
        if not cache.commit(AcquireProgress(), InstallProgress(), allow_unauthenticated=False):
            raise RuntimeError('APT did not complete')
        # Reopen the cache and verify that each approved version actually landed.
        cache.open()
        verified = all(cache[item['package']].is_installed and
                       cache[item['package']].installed.version == item['security']
                       for item in packages)
        return dict(result, state='applied' if verified else 'unknown',
                    pending=inventory(codename, cache),
                    rebootRequired=Path('/var/run/reboot-required').exists())


def maintenance(mode, expected=None):
    if mode not in ('check', 'patch', 'preview', 'apply-reviewed'):
        raise ValueError('invalid mode')
    release = platform.freedesktop_os_release()
    if release['ID'] != 'ubuntu' or release.get('VERSION_CODENAME') not in ('jammy', 'noble'):
        raise ValueError('unsupported OS')
    codename = release['VERSION_CODENAME']
    env = dict(PATH='/usr/sbin:/usr/bin:/sbin:/bin', LC_ALL='C', DEBIAN_FRONTEND='noninteractive')
    command(['/usr/bin/apt-get', '-o', 'APT::Update::Error-Mode=any', 'update'], env)
    if mode in ('preview', 'apply-reviewed'):
        return reviewed_plan(codename, expected)
    before = inventory(codename)
    after = before
    if mode == 'patch':
        if not (ROOT / 'allow-security-updates').is_file():
            raise PermissionError('updates disabled locally')
        if before:
            policy = dict(env, APT_CONFIG=str(ROOT / 'apt.conf'))
            config = subprocess.check_output(['/usr/bin/apt-config', 'dump'], env=policy, text=True)
            origins = [line for line in config.splitlines() if line.lower().startswith(
                ('unattended-upgrade::allowed-origins::', 'unattended-upgrade::origins-pattern::'))]
            if origins != ['Unattended-Upgrade::Allowed-Origins:: "Ubuntu:${distro_codename}-security";'] or (
                    'Unattended-Upgrade::Automatic-Reboot "false";' not in config):
                raise RuntimeError('unexpected APT policy')
            command(['/usr/bin/unattended-upgrade'], policy)
            after = inventory(codename)
    return dict(os=release['PRETTY_NAME'], release=codename, mode=mode, before=before, pending=after,
                manualUpdatesAllowed=(ROOT / 'allow-security-updates').is_file(),
                rebootRequired=Path('/var/run/reboot-required').exists())


if __name__ == '__main__':
    with open('/run/orquestrator-security.lock', 'a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        mode = sys.argv[1] if len(sys.argv) == 2 else ''
        expected = None
        if mode == 'apply-reviewed':
            import re
            expected = sys.stdin.readline(66).strip()
            if not re.fullmatch('[a-f0-9]{64}', expected):
                raise ValueError('invalid fingerprint')
        # APT/dpkg can print progress. Preserve stdout exclusively for the JSON reply.
        if mode in ('preview', 'apply-reviewed'):
            with os.fdopen(os.dup(1), 'w') as output:
                os.dup2(2, 1)
                print(json.dumps(maintenance(mode, expected)), file=output)
        else:
            print(json.dumps(maintenance(mode)))
