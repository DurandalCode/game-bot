"""Run an existing `game_bot.live_bot` player with programmed latency spikes off.

The live roster gives 12 of 24 profiles a `spike_probability`: their client
sleeps 0.8–1.4 tick on purpose, so those commands arrive late in any arena.
This wrapper keeps the profile (strategy, base delay, planner) and only sets
`spike_probability=0`, to check that the arena itself drops no commands.

    python engine/tools/live_bot_nospike.py URL NAME SEED TICK_MS   # GAME_BOT_LIVE_TOKEN in env
"""
import asyncio
from dataclasses import replace
import os
import sys

from game_bot import live_bot

_roster = live_bot.roster


def roster(mixed: bool = False):
    return {name: replace(profile, spike_probability=0.0) for name, profile in _roster(mixed).items()}


live_bot.roster = roster

if __name__ == "__main__":
    url, name, seed, tick_ms = sys.argv[1:]
    profile = roster(mixed=True)[name]
    asyncio.run(live_bot.play(url, profile, int(seed), int(tick_ms), os.environ["GAME_BOT_LIVE_TOKEN"]))
