"""Verify the shipped quality manifest and run each grader's controls offline."""
import json
from pathlib import Path

from grader import CASES, control, revision


def main():
    if not __debug__:
        raise RuntimeError("quality controls require assertions enabled")
    suite = Path(__file__).resolve().parents[1] / "tasks" / "extended"
    seen = set()
    for path in sorted(suite.glob("*.json")):
        case = json.loads(path.read_text())
        number = int(path.name.split("-", 1)[0])
        assert number not in seen, f"duplicate case number {number}"
        seen.add(number)
        fixture = CASES[number]
        assert case["id"] == path.stem.split("-", 1)[1], path
        assert case["repository_revision"] == revision(fixture), f"stale fixture pin in {path}"
        assert fixture["requirement"] in case["prompt"], f"missing grader contract in {path}"
        checks = case["expected"]
        if fixture["kind"] == "explain":
            assert {"assert": "citation-correct", "claim": case["id"]} in checks, path
        else:
            assert {"assert": "tests-pass"} in checks, path
    assert seen == CASES.keys(), f"missing cases {CASES.keys() - seen}"
    print(f"{len(seen)} quality fixture pins and grading contracts matched")
    for number in sorted(seen):
        control(number)
    print(f"{len(seen)} fixture controls passed")


if __name__ == "__main__":
    main()
