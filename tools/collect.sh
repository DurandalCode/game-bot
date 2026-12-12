#!/bin/sh
# Record the arena and keep a second copy of .game-bot outside the repository.
#   tools/collect.sh                 record (read-only) and back up
#   tools/collect.sh --backup-only   only back up, while the bot is playing
# Settings: ARENA, BACKUP.
cd "$(dirname "$0")/.." || exit 1
ARENA="${ARENA:-https://games-test.datsteam.dev}"
BACKUP="${BACKUP:-$HOME/DatsEscape-backup}"
mkdir -p .game-bot "$BACKUP" || exit 1

copy() { cp -R .game-bot/. "$BACKUP/" || echo "BACKUP FAILED: $BACKUP" >&2; }

# Keep the Mac awake while this script runs.
command -v caffeinate >/dev/null && caffeinate -is -w $$ &

echo "backup: $BACKUP (every 15 s)"
if [ "$1" = "--backup-only" ]; then
    trap 'copy; exit 0' INT TERM
    while :; do copy; sleep 15; done
fi
(while :; do copy; sleep 15; done) &
LOOP=$!
trap : INT
python3 tools/escape_record.py --arena "$ARENA"
kill "$LOOP" 2>/dev/null
copy
