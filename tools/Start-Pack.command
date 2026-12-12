#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
printf '%s\n' 'DatsEscape · Pack · games-test.datsteam.dev' 'Оставьте это окно открытым. Для остановки нажмите Ctrl+C.'
exec ./tools/run_pack_test.sh
