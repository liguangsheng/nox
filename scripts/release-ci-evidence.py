"""Verify that the selected GitHub Actions run passed on this release commit."""

import json
import os
import re
import subprocess
import sys
import tempfile


def git(*args, cwd=None):
    env = None
    if cwd is not None:
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        env["GIT_CONFIG_NOSYSTEM"] = "1"
        env["GIT_CONFIG_GLOBAL"] = os.devnull
    return subprocess.run(
        ["git", "-c", "core.fsmonitor=false", "--no-optional-locks", *args],
        cwd=cwd, env=env, capture_output=True, text=True, timeout=30,
    )


def clean_tree(cwd=None):
    # Check both sides: a staged edit reverted in the working tree must still fail.
    for args in (("--cached", "HEAD"), ()):
        if git("diff", "--quiet", "--no-ext-diff", "--no-textconv", *args, "--", ".", cwd=cwd).returncode:
            raise ValueError("tracked changes in the working tree or index")


def repository(remote):
    match = re.fullmatch(r"(?:https://github\.com/|(?:ssh://)?git@github\.com[:/])([\w.-]+/[\w.-]+?)(?:\.git)?", remote, re.ASCII)
    if not match:
        raise ValueError("origin must name a GitHub repository")
    return match[1]


def origin_repository():
    origin = git("remote", "get-url", "origin")
    origin.check_returncode()
    return repository(origin.stdout.strip())


def run_id(reference, repo):
    prefix = f"https://github.com/{repo}/actions/runs/"
    number = reference[len(prefix):] if reference.lower().startswith(prefix.lower()) else reference
    if not re.fullmatch(r"[1-9][0-9]{0,19}", number):
        raise ValueError("expected a GitHub Actions run URL for origin or a numeric run ID")
    return int(number)


def verify(run, requested, repo, head):
    if not isinstance(run, dict) or run.get("id") != requested:
        raise ValueError("run ID does not match")
    for key in ("repository", "head_repository"):
        record = run.get(key)
        name = record.get("full_name") if isinstance(record, dict) else None
        if not isinstance(name, str) or name.lower() != repo.lower():
            raise ValueError("run repository does not match origin")
    if run.get("path", "").split("@", 1)[0] != ".github/workflows/ci.yml":
        raise ValueError("run is not the Nox CI workflow")
    if run.get("head_sha") != head:
        raise ValueError("run commit does not match the release commit")
    if run.get("status") != "completed" or run.get("conclusion") != "success":
        raise ValueError("run did not complete successfully")


def self_test():
    repo, head, number = "owner/project", "1" * 40, 42
    assert repository("git@github.com:owner/project.git") == repo
    assert repository("https://github.com/owner/project.git") == repo
    assert run_id(f"https://github.com/{repo}/actions/runs/42", repo) == number
    assert run_id("42", repo) == number
    for invalid in ("pending-42", "https://github.com/other/project/actions/runs/42"):
        try:
            run_id(invalid, repo)
        except ValueError:
            pass
        else:
            raise AssertionError("invalid CI reference accepted")
    run = {
        "id": number, "repository": {"full_name": repo}, "head_repository": {"full_name": repo},
        "head_sha": head, "path": ".github/workflows/ci.yml", "status": "completed", "conclusion": "success",
    }
    verify(run, number, repo, head)
    for changes in ({"head_sha": "2" * 40}, {"status": "in_progress"}, {"conclusion": "failure"},
                    {"path": ".github/workflows/other.yml"}, {"repository": {"full_name": "owner/other"}}):
        try:
            verify(run | changes, number, repo, head)
        except ValueError:
            pass
        else:
            raise AssertionError("invalid CI evidence accepted")

    with tempfile.TemporaryDirectory(prefix="nox-release-ci-") as cwd:
        for args in (("init", "-q"), ("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                                      "-c", "commit.gpgsign=false", "commit", "-qm", "baseline", "--allow-empty")):
            git(*args, cwd=cwd).check_returncode()
        clean_tree(cwd)
        with open(os.path.join(cwd, "staged"), "w", encoding="utf-8") as fixture:
            fixture.write("new release content\n")
        git("add", "staged", cwd=cwd).check_returncode()
        try:
            clean_tree(cwd)
        except ValueError:
            pass
        else:
            raise AssertionError("staged change accepted")
    print("release CI evidence: self-test ok")


def main():
    try:
        if sys.argv[1:] == ["--self-test"]:
            self_test()
        elif sys.argv[1:] == ["--clean-tree"]:
            clean_tree()
        elif sys.argv[1:] == ["--origin-repository"]:
            print(origin_repository())
        elif len(sys.argv) == 2:
            clean_tree()
            head = git("rev-parse", "--verify", "HEAD")
            head.check_returncode()
            repo = origin_repository()
            number = run_id(sys.argv[1], repo)
            result = subprocess.run(
                ["gh", "api", "--hostname", "github.com", f"repos/{repo}/actions/runs/{number}"],
                capture_output=True, text=True, timeout=30, check=True,
            )
            verify(json.loads(result.stdout), number, repo, head.stdout.strip())
            print(f"GitHub Actions run {number} verified for {head.stdout.strip()}")
        else:
            raise ValueError("expected a run URL or ID; --clean-tree and --self-test are offline")
        return 0
    except FileNotFoundError:
        print("release CI evidence: Git and authenticated GitHub CLI (gh) are required", file=sys.stderr)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
        print("release CI evidence: Git or GitHub could not provide CI evidence", file=sys.stderr)
    except (ValueError, TypeError, AttributeError) as error:
        print(f"release CI evidence: {error}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
