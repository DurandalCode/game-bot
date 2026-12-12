#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

# Reuse Surveyor’s match ID and lock so only one strategy can send moves.
exec .local-runs/customs21-test-launch/game-bot-harness run \
  --contract datsescape \
  --arena https://games-test.datsteam.dev \
  --api-file examples/datsescape-contract.json \
  --policy customs21 \
  --strategy-file examples/datsescape-surveyor.json \
  --token-env DATS_TEAM_TOKEN \
  --match-id datsescape-surveyor-test \
  --data .game-bot/surveyor-test \
  --no-control --no-analyst
