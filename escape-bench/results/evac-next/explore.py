"""Generate an offline viewer for both fixed-map trials."""
import importlib.util
import study

# The previous experiment owns the shared standalone viewer.
location = study.HERE.parent / "evac-lab" / "explore.py"
spec = importlib.util.spec_from_file_location("evac_viewer", location)
viewer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(viewer)
labels = {
    "cartographer": "Картограф", "customs22": "Таможня 2.2",
    "economist": "Экономист", "atlas-rescue": "Atlas Rescue", "atlas-raid": "Atlas Raid",
    "tide-weak": "Tide Weak", "tide-paid": "Tide Paid", "tide-bank": "Tide Bank",
    "tide-cash": "Tide Cash", "tide-finale": "Tide Finale",
}
data = {
    name: viewer.tables(name, folder=study.HERE, labels=labels, count=len(plan.order),
                        per_map=plan.slots)
    for name, plan in [("closing", study.CLOSING), ("control", study.PLAN)]
}
viewer.render(data, {"closing": "Концовка · 64 матча", "control": "Гибриды · 96 матчей"},
              "160 контрольных матчей на 28 картах.", study.HERE / "results.html")
