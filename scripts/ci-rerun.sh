#!/usr/bin/env bash
# Runs again the CI jobs GitHub never gave a runner (D1162). Usage:
#
#   scripts/ci-rerun.sh --decide < jobs.json   # should this run be re-run?
#   scripts/ci-rerun.sh                        # do it, for the run in $RUN_ID
#
# A job that waits for a hosted runner is offered three times, five minutes
# apart, and then cancelled with no step run. `ci-ok` fails for it, as it
# must. `--decide` reads the run's jobs as GitHub's API lists them and exits
# 0 only when such jobs are all that went wrong; anything else is a real
# failure, and running it again would only hide a flaky test.
#
# Without `--decide` it re-runs the failed jobs, waits, and looks again, up
# to $MAX_ATTEMPTS attempts of the run. It waits because GitHub starts no
# workflow for what a workflow's own token did, so no second event is sure
# to come. A run whose branch has moved on is left alone: running it again
# would cancel the newer one, which shares its concurrency group.
# Reads $GH_TOKEN, $REPO, $RUN_ID, $HEAD_REPO, $HEAD_BRANCH and $HEAD_SHA.
set -euo pipefail

MAX_ATTEMPTS=4

decide() {
  jq -e '
    [.jobs[] | select(.conclusion != "success" and .conclusion != "skipped")] as $bad
    | [$bad[] | select(.conclusion == "cancelled" and (.steps | length) == 0)] as $never
    | ($never | length) > 0
      and all($bad[]; .name == "ci-ok" or (.conclusion == "cancelled" and (.steps | length) == 0))
  ' >/dev/null
}

if [ "${1:-}" = "--decide" ]; then
  decide
  exit
fi

run="repos/$REPO/actions/runs/$RUN_ID"
while true; do
  attempt=$(gh api "$run" --jq .run_attempt)
  conclusion=$(gh api "$run" --jq '.conclusion // ""')
  echo "attempt $attempt: $conclusion"
  if [ "$conclusion" != "failure" ]; then
    exit 0
  fi
  if ! gh api "$run/jobs?per_page=100&filter=latest" | decide; then
    echo "Something ran and failed; that is for a person to look at."
    exit 0
  fi
  if [ "$attempt" -ge "$MAX_ATTEMPTS" ]; then
    echo "::warning::GitHub gave a job no runner in $attempt attempts; not trying again."
    exit 0
  fi
  head=$(git ls-remote "https://github.com/$HEAD_REPO" "refs/heads/$HEAD_BRANCH" | cut -f1)
  if [ "$head" != "$HEAD_SHA" ]; then
    echo "The branch is at ${head:-no commit} now; this run is of $HEAD_SHA."
    exit 0
  fi
  echo "A job never got a runner; running it again."
  gh api --method POST "$run/rerun-failed-jobs" >/dev/null
  while true; do
    sleep 60
    state=$(gh api "$run" --jq '"\(.run_attempt) \(.status)"')
    if [ "${state%% *}" -gt "$attempt" ] && [ "${state#* }" = "completed" ]; then
      break
    fi
  done
done
