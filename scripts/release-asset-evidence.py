"""Bind a local build to its files and verify the published GitHub Release."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import quote


SCHEMA = "nox.release-build.v1"
SMOKE_SCHEMA = "nox.release-smoke.v1"
SHA = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[0-9a-f]{64}")
TAG = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")
REPOSITORY = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as file:
        for block in iter(lambda: file.read(128 * 1024), b""):
            sha.update(block)
    return sha.hexdigest()


def record_name(tag):
    return f"nox-build-{tag}.json"


def smoke_record_name(tag):
    return f"nox-smoke-{tag}.json"


def write_smoke_record(directory, tag, commit, expected):
    record = {"schema": SMOKE_SCHEMA, "tag": tag, "commit": commit, "sha256": expected}
    with tempfile.TemporaryDirectory(prefix=".nox-smoke-", dir=directory) as tmp:
        staged = Path(tmp) / smoke_record_name(tag)
        staged.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
        staged.replace(directory / smoke_record_name(tag))


def run_smoke_and_record(directory, tag, commit, required):
    expected = local_digests(directory, tag, commit, required)
    if (os.environ.get("NOX_RELEASE_ASSET_SMOKE_RUN") == "never"
            or os.environ.get("NOX_RELEASE_ASSET_SMOKE_COMPILE_EMBED") == "never"):
        raise ValueError("cannot record smoke evidence when smoke execution is disabled")
    smoke_script = Path(__file__).with_name("release-asset-smoke.sh")
    env = {
        **os.environ,
        "NOX_RELEASE_TAG": tag,
        "NOX_RELEASE_VERSION": tag.removeprefix("v"),
        "NOX_RELEASE_ASSET_MANIFEST": "",
        "NOX_RELEASE_ASSET_SMOKE_RUN": "always",
        "NOX_RELEASE_ASSET_SMOKE_COMPILE_EMBED": "auto",
    }
    with tempfile.TemporaryDirectory(prefix="nox-smoke-input-") as tmp:
        snapshot = Path(tmp).resolve()
        for name, checksum in expected.items():
            copy = snapshot / name
            shutil.copyfile(directory / name, copy)
            if digest(copy) != checksum:
                raise ValueError(f"asset changed while staging smoke input: {name}")
        subprocess.run([str(smoke_script)], env={**env, "NOX_RELEASE_ASSET_DIR": str(snapshot)},
                       timeout=300, check=True)
    if local_digests(directory, tag, commit, required) != expected:
        raise ValueError("asset digests changed during smoke")
    write_smoke_record(directory, tag, commit, expected)
    return expected


def verify_smoke_record(directory, tag, commit, expected):
    smoke_path = directory / smoke_record_name(tag)
    if not smoke_path.is_file():
        raise ValueError(f"missing local smoke record {smoke_path.name}; run release-cutover-check.sh first")
    record = json.loads(smoke_path.read_text(encoding="utf-8"))
    if (not isinstance(record, dict) or record.get("schema") != SMOKE_SCHEMA
            or record.get("tag") != tag or record.get("commit") != commit
            or record.get("sha256") != expected):
        raise ValueError("smoke record does not match the release tag, commit, and asset digests")


def record_build(directory, tag, commit):
    files = sorted((*directory.glob("nox-*.tar.gz"), *directory.glob("nox-*.sha256")))
    if not files:
        raise ValueError("no staged release assets")
    record = {"schema": SCHEMA, "tag": tag, "commit": commit,
              "sha256": {path.name: digest(path) for path in files}}
    with (directory / record_name(tag)).open("x", encoding="utf-8") as file:
        json.dump(record, file, indent=2)
        file.write("\n")


def required_files(tag):
    manifest = Path(__file__).with_name("release-asset-manifest.sh")
    result = subprocess.run([str(manifest)], env={**os.environ, "NOX_RELEASE_TAG": tag},
                            capture_output=True, text=True, timeout=30, check=True)
    names = result.stdout.splitlines()
    prefix = re.compile(rf"nox-(?:cli|embed)-{re.escape(tag)}-[A-Za-z0-9_.-]+")
    if not names or len(set(names)) != len(names) or not all(prefix.fullmatch(n) for n in names):
        raise ValueError("invalid required asset manifest")
    return [name + suffix for name in names for suffix in (".tar.gz", ".sha256")]


def local_digests(directory, tag, commit, required):
    build_path = directory / record_name(tag)
    if not build_path.is_file():
        raise ValueError(f"missing local build record {build_path.name}")
    record = json.loads(build_path.read_text(encoding="utf-8"))
    if (not isinstance(record, dict) or record.get("schema") != SCHEMA
            or record.get("tag") != tag or record.get("commit") != commit
            or not isinstance(record.get("sha256"), dict)):
        raise ValueError("build record does not match the release tag and commit")
    expected = {}
    for name in required:
        recorded = record["sha256"].get(name)
        if not isinstance(recorded, str) or not DIGEST.fullmatch(recorded):
            raise ValueError(f"build record is missing a digest for {name}")
        if digest(directory / name) != recorded:
            raise ValueError(f"local digest does not match the build record for {name}")
        expected[name] = recorded
    for name in required:
        if name.endswith(".tar.gz"):
            sidecar = directory / (name.removesuffix(".tar.gz") + ".sha256")
            checksum = expected[name]
            if sidecar.read_bytes() not in (f"{checksum}  {name}\n".encode(),
                                             f"{checksum} *{name}\n".encode()):
                raise ValueError(f"sidecar does not match {name}")
    return expected


def github_api(path, paginate=False):
    args = ["gh", "api", "--hostname", "github.com"]
    if paginate:
        args.extend(["--paginate", "--slurp"])
    try:
        result = subprocess.run([*args, path], capture_output=True, text=True, timeout=30, check=True)
    except (OSError, subprocess.SubprocessError) as error:
        raise ValueError(f"remote evidence unavailable for {path}") from error
    return json.loads(result.stdout)


def verify_tag(api, base, tag, commit):
    ref = api(f"{base}/git/ref/tags/{quote(tag, safe='')}")
    if not isinstance(ref, dict) or ref.get("ref") != f"refs/tags/{tag}":
        raise ValueError("remote tag ref does not match")
    obj = ref.get("object")
    for _ in range(16):
        if not isinstance(obj, dict):
            break
        sha = obj.get("sha")
        if not isinstance(sha, str) or not SHA.fullmatch(sha):
            break
        if obj.get("type") == "commit" and sha == commit:
            return
        if obj.get("type") != "tag":
            break
        annotation = api(f"{base}/git/tags/{sha}")
        if not isinstance(annotation, dict) or annotation.get("sha") != sha:
            break
        obj = annotation.get("object")
    raise ValueError("remote tag does not resolve to the release commit")


def verify_published(repository, tag, commit, expected, api=github_api):
    base = f"repos/{repository}"
    release = api(f"{base}/releases/tags/{quote(tag, safe='')}")
    if (not isinstance(release, dict) or release.get("tag_name") != tag
            or release.get("draft") is not False or release.get("prerelease") is not False
            or type(release.get("id")) is not int or release["id"] <= 0):
        raise ValueError("expected a published production Release for the tag")
    verify_tag(api, base, tag, commit)
    pages = api(f"{base}/releases/{release['id']}/assets?per_page=100", paginate=True)
    if not isinstance(pages, list) or not all(isinstance(page, list) for page in pages):
        raise ValueError("invalid remote asset list")
    matched = set()
    for page in pages:
        for asset in page:
            if not isinstance(asset, dict) or not isinstance(asset.get("name"), str):
                raise ValueError("invalid remote asset metadata")
            name = asset["name"]
            if name not in expected:
                continue
            if name in matched or asset.get("state") != "uploaded":
                raise ValueError(f"remote asset is duplicated or not uploaded: {name}")
            if not asset.get("digest"):
                raise ValueError(f"remote digest unavailable for {name}")
            if asset["digest"] != f"sha256:{expected[name]}":
                raise ValueError(f"remote digest does not match the build record for {name}")
            matched.add(name)
    if missing := expected.keys() - matched:
        raise ValueError(f"missing remote assets: {', '.join(sorted(missing))}")


def self_test():
    tag, commit, repo = "v0.0.5", "1" * 40, "owner/project"
    required = required_files(tag)
    assert len(required) == 6

    def rejects(expected_error, call, *args):
        try:
            call(*args)
        except ValueError as error:
            assert expected_error in str(error), error
        else:
            raise AssertionError(f"missing error: {expected_error}")

    with tempfile.TemporaryDirectory(prefix="nox-release-assets-") as tmp:
        directory = Path(tmp)
        for name in required:
            if name.endswith(".tar.gz"):
                archive = directory / name
                archive.write_text(name, encoding="ascii")
                (directory / (name.removesuffix(".tar.gz") + ".sha256")).write_text(
                    f"{digest(archive)}  {name}\n", encoding="ascii"
                )
        record_build(directory, tag, commit)
        expected = local_digests(directory, tag, commit, required)
        rejects("build record does not match", local_digests, directory, tag, "2" * 40, required)
        rejects("missing local smoke record", verify_smoke_record, directory, tag, commit, expected)
        write_smoke_record(directory, tag, commit, expected)
        verify_smoke_record(directory, tag, commit, expected)
        rejects("smoke record does not match", verify_smoke_record, directory, tag, "2" * 40, expected)
        rejects(
            "smoke record does not match",
            verify_smoke_record,
            directory,
            tag,
            commit,
            {**expected, required[0]: "0" * 64},
        )
        (directory / required[0]).write_bytes(b"changed")
        rejects("local digest does not match", local_digests, directory, tag, commit, required)
        (directory / record_name(tag)).unlink()
        record_build(directory, tag, commit)
        rejects("sidecar does not match", local_digests, directory, tag, commit, required)

    ref = {"ref": f"refs/tags/{tag}", "object": {"type": "commit", "sha": commit}}
    release = {"id": 5, "tag_name": tag, "draft": False, "prerelease": False}
    assets = [{"name": name, "state": "uploaded", "digest": f"sha256:{sha}"}
              for name, sha in expected.items()]
    replies = {f"repos/{repo}/releases/tags/{tag}": release,
               f"repos/{repo}/git/ref/tags/{tag}": ref,
               f"repos/{repo}/releases/5/assets?per_page=100": [assets[:3], assets[3:]]}

    def fixture_api(path, paginate=False):
        assert paginate == ("/assets?" in path)
        return replies[path]

    args = repo, tag, commit, expected, fixture_api
    verify_published(*args)
    annotation = "3" * 40
    ref["object"] = {"type": "tag", "sha": annotation}
    replies[f"repos/{repo}/git/tags/{annotation}"] = {
        "sha": annotation, "object": {"type": "commit", "sha": commit},
    }
    verify_published(*args)
    replies[f"repos/{repo}/git/tags/{annotation}"]["object"]["sha"] = "4" * 40
    rejects("remote tag does not resolve", verify_published, *args)
    ref["object"] = {"type": "commit", "sha": commit}
    release["draft"] = True
    rejects("published production Release", verify_published, *args)
    release["draft"] = False
    release["tag_name"] = "v0.0.4"
    rejects("published production Release", verify_published, *args)
    release["tag_name"] = tag
    assets[0]["digest"] = f"sha256:{'0' * 64}"
    rejects("remote digest does not match", verify_published, *args)
    assets[0]["digest"] = None
    rejects("remote digest unavailable", verify_published, *args)
    assets[0]["digest"] = f"sha256:{expected[assets[0]['name']]}"
    replies[f"repos/{repo}/releases/5/assets?per_page=100"][1].pop()
    rejects("missing remote assets", verify_published, *args)
    print("release asset evidence: self-test ok")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("record", "local", "smoke", "published"))
    parser.add_argument("tag")
    parser.add_argument("commit")
    parser.add_argument("directory", type=Path)
    parser.add_argument("repository", nargs="?")
    args = parser.parse_args()
    if not TAG.fullmatch(args.tag) or not SHA.fullmatch(args.commit):
        parser.error("expected a release tag and a full Git commit SHA")
    if args.mode == "published":
        if not args.repository or not REPOSITORY.fullmatch(args.repository):
            parser.error("expected the GitHub repository from origin")
    elif args.repository is not None:
        parser.error("repository is only used in published mode")
    if args.mode == "record":
        record_build(args.directory, args.tag, args.commit)
        return
    required = required_files(args.tag)
    if args.mode == "smoke":
        expected = run_smoke_and_record(args.directory, args.tag, args.commit, required)
        print(f"smoke asset evidence recorded for {args.tag}: {len(expected)} files")
        return
    expected = local_digests(args.directory, args.tag, args.commit, required)
    if args.mode == "published":
        verify_smoke_record(args.directory, args.tag, args.commit, expected)
        verify_published(args.repository, args.tag, args.commit, expected)
    print(f"{args.mode} asset evidence verified for {args.tag}: {len(expected)} files")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"release asset evidence: {error}", file=sys.stderr)
        sys.exit(1)
