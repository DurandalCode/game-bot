#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

exec .local-runs/surveyor-test-launch/game-bot-harness run \
  --contract datsescape \
  --arena https://games-test.datsteam.dev \
  --api-file examples/datsescape-contract.json \
  --policy surveyor \
  --strategy-file examples/datsescape-surveyor.json \
  --token-env DATS_TEAM_TOKEN \
  --match-id "${1:-datsescape-surveyor-test}" \
  --data .game-bot/surveyor-test \
  --no-control --no-analyst
