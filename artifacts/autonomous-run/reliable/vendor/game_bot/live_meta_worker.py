import asyncio
import json
import sys

from .live_target import LiveAnalyst


async def review(model: str, case: dict) -> dict:
    result = await LiveAnalyst(model, None, native_search=True).review(case)
    decision = result.decision
    active = case["strategy"]
    patch = {}
    if decision.strategy is not None:
        proposed = decision.strategy.model_dump(mode="json")
        for field in ("mode", "reward_weight", "collision_weight", "mobility_weight", "rule_estimates"):
            if active[field] != proposed[field]:
                patch[field] = proposed[field]
        for section in ("search", "analysis"):
            patch.update({
                key: value for key, value in proposed[section].items()
                if key != "selector" and value != active[section][key]
            })
    return {
        "patch": patch,
        "evidence": {
            "reasons": [decision.reason] if result.verification["passed"] else [],
            "cited": decision.evidence,
            "model": model,
            "input_tokens": result.input_tokens,
            "output_tokens": result.output_tokens,
            **result.verification,
        },
    }


if __name__ == "__main__":
    print(json.dumps(asyncio.run(review(sys.argv[1], json.load(sys.stdin)))))
