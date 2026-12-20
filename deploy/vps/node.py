#!/usr/bin/python3 -I
"""Fixed, host-local security maintenance entry point. Install root-owned."""
import fcntl
import json
import os
import platform
import subprocess
import sys
from pathlib import Path

ROOT = Path('/etc/orquestrator-vps')


def inventory(codename):
    import apt
    import apt_pkg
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


def maintenance(mode):
    if mode not in ('check', 'patch'):
        raise ValueError('invalid mode')
    release = platform.freedesktop_os_release()
    if release['ID'] != 'ubuntu' or release.get('VERSION_CODENAME') not in ('jammy', 'noble'):
        raise ValueError('unsupported OS')
    codename = release['VERSION_CODENAME']
    env = dict(PATH='/usr/sbin:/usr/bin:/sbin:/bin', LC_ALL='C', DEBIAN_FRONTEND='noninteractive')
    command(['/usr/bin/apt-get', '-o', 'APT::Update::Error-Mode=any', 'update'], env)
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
                rebootRequired=Path('/var/run/reboot-required').exists())


if __name__ == '__main__':
    with open('/run/orquestrator-security.lock', 'a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        print(json.dumps(maintenance(sys.argv[1] if len(sys.argv) == 2 else '')))
