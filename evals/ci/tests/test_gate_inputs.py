"""Regression checks for SuiteReport scoring and baseline integrity."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

COMPARATOR = Path(__file__).resolve().parents[1] / "compare_baseline.py"


class GateInputs(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.report = self.root / "report.json"
        self.baseline = self.root / "baseline.json"
        self.case = dict(case_id="case", run_completed=True, within_duration=True,
                         within_cost=True, assertion_results=[dict(label="ok", passed=True)])
        self.initial = dict(total=1, passed=1, success_rate=1.0, case_results={"case": True})
        self.baseline.write_text(json.dumps([self.initial]))

    def check_gate(self, rows, expected, *args):
        self.report.write_text(json.dumps({"results": rows}))
        before = self.baseline.read_bytes()
        result = subprocess.run(
            [sys.executable, "-B", COMPARATOR, self.report, "--baseline", self.baseline, *args],
            cwd=self.root, text=True, capture_output=True, timeout=10,
        )
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        if expected or "--update-baseline" not in args:
            self.assertEqual(before, self.baseline.read_bytes())
        return result

    def test_empty_assertions_fail_even_within_budgets(self):
        result = self.check_gate([{**self.case, "assertion_results": []}], 1)
        self.assertIn("0/1", result.stdout)

    def test_invalid_scores_cannot_be_accepted(self):
        for rows in ([], [None], [self.case, self.case],
                     [{**self.case, "case_id": " "}],
                     [{**self.case, "within_cost": "false"}],
                     [{**self.case, "run_completed": 1}],
                     [{**self.case, "assertion_results": {}}],
                     [{**self.case, "run_completed": False, "assertion_results": [{"passed": 1}]}]):
            with self.subTest(rows=rows):
                self.check_gate(rows, 2, "--update-baseline")

    def test_bad_baseline_stays_untouched(self):
        for changes in ({"total": 5}, {"passed": True}, {"success_rate": 0.25},
                        {"case_results": {"case": 1}}):
            with self.subTest(changes=changes):
                self.baseline.write_text(json.dumps([{**self.initial, **changes}]))
                self.check_gate([self.case], 2, "--update-baseline")

    def test_reviewed_update_requires_complete_corpus(self):
        corpus = self.root / "suite"
        corpus.mkdir()
        args = ("--update-baseline", "--corpus-dir", corpus)
        (corpus / "first.json").write_text('{"id":"case"}')
        extra = corpus / "other.json"
        extra.write_text('{"id":"missing"}')
        self.check_gate([self.case], 1, *args)
        extra.write_text('{"id":" "}')
        self.check_gate([self.case], 2, *args)
        extra.unlink()
        self.check_gate([self.case], 0, *args)
        self.assertEqual(len(json.loads(self.baseline.read_text())), 2)

    def test_matching_report_and_legacy_missing_completion(self):
        self.check_gate([self.case], 0)
        del self.case["run_completed"]  # Rust deserializes this as false.
        self.check_gate([self.case], 1)
