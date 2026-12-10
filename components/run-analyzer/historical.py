"""Keep shared-map benchmark matches outside the paired analysis."""

from arena_log import decode, int_value, label, require


def historical_report(path):
    data = decode(path.read_text(encoding="utf-8"))
    results = []
    ids = set()
    for match in data["matches"]:
        match_id = label(match["match_id"], "match_id")
        require(match_id not in ids, "повтор id матча старой серии")
        ids.add(match_id)
        players = {}
        for profile, result in match["players"].items():
            players[profile] = {
                **{field: result[field] for field in
                   ("points", "rank", "collisions", "survived", "accepted", "missed", "rejected_late")
                   if field in result},
                "spawn": result.get("spawn"), "reviews": result.get("reviews"),
                "profile_updates": match.get("changes", {}).get(profile),
            }
        results.append({"match_id": match_id, "seed": int_value(match["seed"], "seed"), "profiles": players,
                        "log": match.get("log"), "rule_changes": match.get("rule_changes", [])})
    return {"schema_version": 1, "source": str(path.resolve()), "input_type": "shared_map_history",
            "n_shared_matches": len(results), "n_usable_matches": 0, "matches": results, "comparisons": []}
