"""Per-MR version reconciliation for the launcher (design §2a).

Master's Cargo.toml base x.y must reflect its content as each merge
lands. Every MR pipeline runs this reconciler: it derives the required
x.y for the MR (master's Cargo.toml base advanced by the MR's semver::*
bump), compares it with the MR branch's Cargo.toml base, and - when they
differ - commits the corrected version lines (the [package] version in
Cargo.toml and the root package entry in Cargo.lock) onto the MR branch
as the release bot and pushes, which retriggers the pipeline; the next
run reaches the fixpoint.

The bump comes ONLY from the MR's semver::* label. Agents set the label
when they open an MR; a missing (or conflicting) label fails the job
with a clear message.

CI contract (stdlib-only; the job image has no PyYAML):
- the job runs on MR pipelines only and skips non-master targets;
- the push credential is the masked, NON-protected Developer-role
  project access token in VERSION_RECONCILE_TOKEN (protected variables
  do not reach MR pipelines; a job-token push would not retrigger the
  pipeline);
- after a reconciliation the job exits non-zero ("version reconciled,
  rerunning") - the push-triggered pipeline is the MR's new head
  pipeline and reaches the fixpoint.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import urllib.request

BOT_NAME = "JIPipe Release Bot"
BOT_EMAIL = "release-bot@noreply.hki-jena.de"

MARKER_TO_BUMP = {
    "semver::major": "major",
    "semver::minor": "minor",
    "semver::nobump": "none",
    # alias: both mean 'no bump'
    "semver::none": "none",
}

BUMP_ORDER = ("none", "minor", "major")

# the version-line shape a bot commit may touch
_VERSION_LINE = re.compile(r'^version = "[^"]*"$')
# the root package entry in Cargo.lock: the adjacent
# name = "jipipe-launcher" / version = "..." pair
_LOCK_ROOT_ENTRY = re.compile(
    r'(?m)^(name = "jipipe-launcher"\nversion = ")[^"]*(")$'
)
# the [package] version line in Cargo.toml (first ^version = " line)
_CARGO_VERSION_LINE = re.compile(r'(?m)^version = "([^"]*)"$')

_XY_PATTERN = re.compile(r"^(\d+)\.(\d+)\.")
_XYZ_PATTERN = re.compile(r"^\d+\.\d+\.\d+$")


class ReconcileError(Exception):
    """The MR cannot be reconciled; the job fails closed."""


def advance_xy(xy, bump):
    """Advance an x.y base by one bump; major resets minor to zero."""
    if bump not in BUMP_ORDER:
        raise ValueError(
            f"invalid bump {bump!r} (allowed: {', '.join(BUMP_ORDER)})"
        )
    major, _, minor = xy.partition(".")
    if not major.isdigit() or not minor.isdigit():
        raise ValueError(f"not an x.y base version: {xy!r}")
    if bump == "major":
        return f"{int(major) + 1}.0"
    if bump == "minor":
        return f"{major}.{int(minor) + 1}"
    return xy


def base_xy(version):
    """The x.y base of a Cargo version (2.2.0 -> 2.2)."""
    match = _XY_PATTERN.match(version)
    if not match:
        raise ReconcileError(
            f"cannot derive the x.y base from version {version!r}"
        )
    return f"{match.group(1)}.{match.group(2)}"


def normalized_version(old_version, new_xy):
    """The Cargo version with its x.y base replaced; the patch digit
    resets to 0 (z is the publication pipeline's IID, never committed)."""
    if not _XYZ_PATTERN.match(old_version):
        raise ReconcileError(f"cannot rewrite version {old_version!r}")
    return f"{new_xy}.0"


def marker_bump(labels):
    """(bump, marker) from the MR labels, or None when no marker is set.

    A conflicting set (e.g. semver::minor and semver::major together)
    fails closed: guessing one of them would silently decide a version.
    """
    detected = {}
    for label in labels or ():
        text = str(label).strip()
        if text in MARKER_TO_BUMP:
            detected[MARKER_TO_BUMP[text]] = text
    if not detected:
        return None
    if len(detected) > 1:
        raise ReconcileError(
            "conflicting semver markers on the MR ("
            + ", ".join(sorted(detected.values()))
            + "); keep exactly one"
        )
    (bump, marker), = detected.items()
    return bump, marker


def _git(repo, *args):
    result = subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise ReconcileError(
            f"git {' '.join(args)} failed: {result.stderr.strip()}"
        )
    return result.stdout.strip()


def _cargo_version_from_text(text, where):
    match = _CARGO_VERSION_LINE.search(text)
    if not match:
        raise ReconcileError(
            f"{where} declares no package version line (^version = \")"
        )
    return match.group(1)


def read_cargo_version(repo):
    """The [package] version from the checkout's Cargo.toml."""
    path = os.path.join(str(repo), "Cargo.toml")
    try:
        with open(path) as handle:
            text = handle.read()
    except OSError as error:
        raise ReconcileError(f"cannot read {path}: {error}") from error
    return _cargo_version_from_text(text, "Cargo.toml")


def read_cargo_version_of_ref(repo, ref):
    """The [package] version of Cargo.toml at a git ref."""
    result = _git(repo, "show", f"{ref}:Cargo.toml")
    return _cargo_version_from_text(result, f"Cargo.toml at {ref}")


def _rewrite_version_lines(repo, new_version):
    """Write the required version into Cargo.toml and the root package
    entry of Cargo.lock; returns the changed paths relative to repo."""
    toml_path = os.path.join(str(repo), "Cargo.toml")
    try:
        with open(toml_path) as handle:
            toml_text = handle.read()
    except OSError as error:
        raise ReconcileError(f"cannot read {toml_path}: {error}") from error
    new_toml, toml_count = _CARGO_VERSION_LINE.subn(
        lambda match: f'version = "{new_version}"', toml_text, count=1
    )
    if toml_count != 1:
        raise ReconcileError("Cargo.toml carries no [package] version line")
    lock_path = os.path.join(str(repo), "Cargo.lock")
    try:
        with open(lock_path) as handle:
            lock_text = handle.read()
    except OSError as error:
        raise ReconcileError(f"cannot read {lock_path}: {error}") from error
    new_lock, lock_count = _LOCK_ROOT_ENTRY.subn(
        lambda match: match.group(1) + new_version + match.group(2), lock_text
    )
    if lock_count != 1:
        raise ReconcileError(
            'Cargo.lock carries no root "jipipe-launcher" version entry '
            '(the adjacent name/version pair)'
        )
    with open(toml_path, "w") as handle:
        handle.write(new_toml)
    with open(lock_path, "w") as handle:
        handle.write(new_lock)
    return ["Cargo.toml", "Cargo.lock"]


def _assert_version_lines_only(repo):
    """Every staged diff line must be a version token.

    The bot commit touches version lines only (plus the unchanged
    Cargo.lock name line as context) - any other diff would be a bug
    and fails the job. Runs after staging so a bad rewrite is caught.
    """
    diff = _git(repo, "diff", "--unified=0", "--staged")
    for line in diff.splitlines():
        if line.startswith(("+++", "---", "diff ", "index ", "@@")):
            continue
        if not (line.startswith("+") or line.startswith("-")):
            continue
        if not _VERSION_LINE.match(line[1:]):
            raise ReconcileError(
                "the reconciler commit would change more than version "
                f"lines: {line!r}"
            )


def plan(repo, master_ref, labels):
    """The reconciliation requirement for the branch checked out in repo.

    Returns (current_xy, master_xy, required_xy, bump, marker,
    action) where action is "pass" (the branch already carries the
    required base) or "commit" (the bot must write the corrected
    version lines). Fails closed when no marker is set.
    """
    detected = marker_bump(labels)
    if detected is None:
        raise ReconcileError(
            "no semver::* marker on the MR; set semver::minor, semver::major "
            "or semver::nobump so the released version can be derived "
            "(agents set it when opening the MR; maintenance-only changes "
            "use semver::nobump)"
        )
    bump, marker = detected
    master_xy = base_xy(read_cargo_version_of_ref(repo, master_ref))
    current_xy = base_xy(read_cargo_version(repo))
    required_xy = advance_xy(master_xy, bump)
    action = "pass" if current_xy == required_xy else "commit"
    return {
        "current_xy": current_xy,
        "master_xy": master_xy,
        "required_xy": required_xy,
        "bump": bump,
        "marker": marker,
        "action": action,
    }


def apply(repo, requirement):
    """Write the required base version onto the checkout's Cargo files
    and commit as the release bot. Returns the new commit SHA."""
    old_version = read_cargo_version(repo)
    new_version = normalized_version(old_version, requirement["required_xy"])
    if old_version == new_version:
        raise ReconcileError(
            f"the plan wants a commit but the version is already {old_version}"
        )
    changed = _rewrite_version_lines(repo, new_version)
    _git(repo, "add", "--", *changed)
    _assert_version_lines_only(repo)
    _git(
        repo,
        "-c",
        f"user.name={BOT_NAME}",
        "-c",
        f"user.email={BOT_EMAIL}",
        "commit",
        "-q",
        "-m",
        "chore: bump base version to {} (semver {})\n\n"
        "Reconciled by the release controller: master is at {}, the MR "
        "carries {}.\nThe version z stays the publication pipeline's "
        "IID.".format(
            requirement["required_xy"],
            requirement["bump"],
            requirement["master_xy"],
            requirement["marker"],
        ),
    )
    return _git(repo, "rev-parse", "HEAD")


def push(repo, source_branch, push_url):
    """Push the checkout's HEAD to the MR's source branch."""
    _git(repo, "push", "-q", push_url, f"HEAD:refs/heads/{source_branch}")


def build_push_url(repository, token):
    """The push URL authenticated as the reconciler, or None when the
    repository URL is not HTTP(S).

    GitLab's CI_REPOSITORY_URL embeds the job token as userinfo
    (https://gitlab-ci-token:<job-token>@host/path); that userinfo is
    stripped BEFORE ours is substituted, otherwise the URL carries a
    double userinfo, which libcurl rejects ("URL rejected: Port number
    was not a decimal number").
    """
    repository = re.sub(r"(https?://)[^/@]+@", r"\1", repository or "")
    if not (repository.startswith("http://") or repository.startswith("https://")):
        return None
    # the same host/path, authenticated as the reconciler token
    return re.sub(
        r"(https?://)",
        lambda match: match.group(1) + "reconciler:" + token + "@",
        repository,
    )


def reconcile(repo, source_branch, target_branch, labels, master_ref="origin/master",
              push_url=None):
    """One reconciler run. Returns ("skipped"|"pass"|"reconciled", message).

    skipped: the MR is not the reconciler's business (non-master target,
    controller-generated promotion source).
    pass: fixpoint - nothing to write.
    reconciled: the bot commit exists and was pushed (when push_url is
    given); the caller must exit non-zero so the rerun takes over.
    """
    if target_branch != "master":
        return "skipped", (
            f"the reconciler manages master only (target: {target_branch})"
        )
    if source_branch.startswith("promotion/"):
        return "skipped", (
            "controller-generated promotion MRs carry their own version "
            "normalization"
        )
    requirement = plan(repo, master_ref, labels)
    if requirement["action"] == "pass":
        return "pass", (
            "the MR base {} already matches master {} advanced by {}".format(
                requirement["current_xy"],
                requirement["master_xy"],
                requirement["bump"],
            )
        )
    apply(repo, requirement)
    message = "version reconciled to {} ({}); rerunning".format(
        requirement["required_xy"], requirement["marker"]
    )
    if push_url:
        push(repo, source_branch, push_url)
        message += "; pushed to " + source_branch
    return "reconciled", message


def fetch_mr_labels(gitlab_url, project_id, mr_iid, token):
    """The MR's labels from the GitLab API (stdlib urllib)."""
    url = "{}/projects/{}/merge_requests/{}".format(
        gitlab_url.rstrip("/"), project_id, mr_iid
    )
    request = urllib.request.Request(url, headers={"PRIVATE-TOKEN": token})
    try:
        # the timeout keeps a hung GitLab API from burning runner minutes
        with urllib.request.urlopen(request, timeout=30) as response:
            merge_request = json.load(response)
    except (OSError, ValueError) as error:
        raise ReconcileError(
            f"cannot fetch the MR labels from {url}: {error}"
        ) from error
    return merge_request.get("labels", [])


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="ci.reconcile",
        description="the per-MR version reconciler (design §2a)",
    )
    parser.add_argument("--repo", default=".")
    parser.add_argument("--source-branch", required=True)
    parser.add_argument("--target-branch", required=True)
    parser.add_argument(
        "--labels",
        default="",
        help="comma-separated MR labels; when absent, the labels are "
        "fetched from GitLab with --mr-iid and VERSION_RECONCILE_TOKEN",
    )
    parser.add_argument("--mr-iid", type=int, default=None)
    parser.add_argument(
        "--project-id",
        default=os.environ.get("CI_PROJECT_ID", ""),
    )
    parser.add_argument(
        "--gitlab-url",
        default=os.environ.get("CI_API_V4_URL", ""),
        help="the GitLab API base (CI_API_V4_URL)",
    )
    args = parser.parse_args(argv)

    labels = [label for label in args.labels.split(",") if label.strip()]
    if not labels:
        token = os.environ.get("VERSION_RECONCILE_TOKEN", "")
        if not (args.mr_iid and args.gitlab_url and token and args.project_id):
            print(
                "version_reconcile: FAIL: no labels given and none can be "
                "fetched (need --mr-iid, --gitlab-url, --project-id and "
                "VERSION_RECONCILE_TOKEN)"
            )
            return 1
        try:
            labels = fetch_mr_labels(
                args.gitlab_url, args.project_id, args.mr_iid, token
            )
        except ReconcileError as error:
            print(f"version_reconcile: FAIL: {error}")
            return 1

    push_token = os.environ.get("VERSION_RECONCILE_TOKEN", "")
    push_url = None
    if push_token:
        push_url = build_push_url(
            os.environ.get("CI_REPOSITORY_URL", ""), push_token
        )
    try:
        outcome, message = reconcile(
            args.repo,
            args.source_branch,
            args.target_branch,
            labels,
            push_url=push_url,
        )
    except ReconcileError as error:
        print(f"version_reconcile: FAIL: {error}")
        return 1
    if outcome == "reconciled":
        if not push_url:
            if not push_token:
                print(
                    "version_reconcile: FAIL: " + message + " - but "
                    "VERSION_RECONCILE_TOKEN is not set, so the correction "
                    "cannot be pushed. Create a masked, NON-protected project "
                    "access token (Developer role, write_repository scope) in "
                    "the CI/CD variable VERSION_RECONCILE_TOKEN."
                )
            else:
                print(
                    "version_reconcile: FAIL: " + message + " - but "
                    "CI_REPOSITORY_URL is not set or not HTTP(S); cannot "
                    "build the push URL."
                )
            return 1
        print("version_reconcile: " + message)
        return 1
    print("version_reconcile: OK (" + outcome + "): " + message)
    return 0


if __name__ == "__main__":
    sys.exit(main())
