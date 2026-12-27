"""Fixed read-only command sent to an SSH server. Uses the server's APT cache."""
import json
import os
import sys


def scan():
    release = {}
    with open("/etc/os-release", encoding="utf-8") as source:
        for line in source:
            key, sep, value = line.partition("=")
            if sep:
                release[key] = value.strip().strip('"')
    codename = release.get("VERSION_CODENAME", "")
    if release.get("ID") != "ubuntu" or not codename:
        sys.exit(40)

    try:
        import apt_pkg
    except ImportError:
        sys.exit(41)

    apt_pkg.init_config()
    # Build the cache in memory. Do not refresh indexes or mutate APT state.
    apt_pkg.config.set("Dir::Cache::pkgcache", "")
    apt_pkg.config.set("Dir::Cache::srcpkgcache", "")
    apt_pkg.init_system()
    cache = apt_pkg.Cache()
    policy = apt_pkg.DepCache(cache)
    sources = apt_pkg.SourceList()
    sources.read_main_list()

    pockets = {
        ("Ubuntu", codename + "-security"),
        ("UbuntuESM", codename + "-infra-security"),
        ("UbuntuESMApps", codename + "-apps-security"),
    }
    ubuntu_origins = {origin for origin, _ in pockets}
    security_files = {}
    trusted_ubuntu = set()
    for package_file in cache.file_list:
        if package_file.origin not in ubuntu_origins:
            continue
        index = sources.find_index(package_file)
        if not index or not index.is_trusted:
            continue
        trusted_ubuntu.add(package_file.id)
        origin = (package_file.origin, package_file.archive)
        if origin in pockets:
            security_files[package_file.id] = package_file

    if not security_files:
        sys.exit(42)
    oldest = min(int(os.stat(file.filename).st_mtime) for file in security_files.values())

    updates = []
    for package in cache.packages:
        installed = package.current_ver
        if installed is None:
            continue
        candidate = policy.get_candidate_ver(package)
        if (candidate is None
                or apt_pkg.version_compare(candidate.ver_str, installed.ver_str) <= 0
                or not any(file.id in trusted_ubuntu for file, _ in candidate.file_list)):
            continue

        best = None
        for version in package.version_list:
            if (apt_pkg.version_compare(version.ver_str, installed.ver_str) <= 0
                    or apt_pkg.version_compare(version.ver_str, candidate.ver_str) > 0):
                continue
            origins = sorted({security_files[file.id].archive
                              for file, _ in version.file_list if file.id in security_files})
            if origins and (best is None or apt_pkg.version_compare(version.ver_str, best[0]) > 0):
                best = (version.ver_str, origins)
        if best is None:
            continue
        security_version, origins = best
        updates.append(dict(
            package=package.get_fullname(True),
            installed=installed.ver_str,
            security=security_version,
            candidate=candidate.ver_str,
            origins=origins,
        ))
    updates.sort(key=lambda item: item["package"])
    print("ORQ_PATCHES_V1 " + json.dumps(dict(
        ubuntu=codename, oldest_index=oldest, total=len(updates), packages=updates[:200],
    ), separators=(",", ":")))


if __name__ == "__main__":
    scan()
