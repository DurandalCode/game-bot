---
name: analyze-game-strategy
description: Review Game Bot strategy from a supplied observation and recent outcomes. Use for the strategy evaluation runner or to interpret a match snapshot and return a bounded strategy decision.
---

Use the supplied score gap, remaining turns, mobility and recent collisions to estimate the benefit of changing the strategy.

- Compare recent gain and losses against the score needed and the number of turns left. A lead favors a safe route if risks threaten it. A late deficit favors higher rewards when the current snapshot shows a reachable opportunity.
- Check whether a pattern persists over several turns. A lead change alone is weak evidence if the score gap is small and the current strategy is still gaining.
- Treat the public rules as a starting hypothesis. Compare observed rewards and consequences with predictions before estimating a hidden change. Use a rule estimate only when the evidence identifies the value. Preserve uncertainty when several explanations fit.
- Propose the smallest mode, weight, or rule estimate change that addresses the evidence. Cite the exact supplied observation IDs and explain the expected effect. When the evidence does not justify a change, return keep.
