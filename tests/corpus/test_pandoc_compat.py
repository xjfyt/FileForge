import json
from pathlib import Path
import tempfile
import unittest

import pandoc_compat as audit


class PandocCompatibilityTests(unittest.TestCase):
    def test_comparison_distinguishes_wrapping_and_formatting_changes_from_text_loss(self):
        old = {"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [
            {"t": "Para", "c": [{"t": "Str", "c": "标题"}, {"t": "SoftBreak"},
                                 {"t": "Strong", "c": [{"t": "Str", "c": "要点"}]}]},
        ]}
        new = {**old, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "标题 要点"}]}]}
        result = audit.compare((old, audit.ast_metrics(old), 1), (new, audit.ast_metrics(new), 0))
        self.assertFalse(result["ast_equal"])
        self.assertTrue(result["text_equal"])
        self.assertEqual(result["structure_delta"], {"Strong": -1})
        self.assertEqual(result["embedded_media_counts"], [1, 0])

    def test_verification_requires_matching_manifest_output_digest_and_job_location(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch).resolve()
            job = root / "job"
            job.mkdir()
            output = job / "document.html"
            output.write_text("<p>hello</p>", encoding="utf-8")
            report = {"outputs": [{"path": str(output), "size_bytes": output.stat().st_size,
                                    "sha256": audit.digest(output)}]}
            manifest = job / "manifest.json"
            manifest.write_text(json.dumps(report), encoding="utf-8")
            self.assertEqual(audit.verified_output(report, root, ".html", "document.html"), output)
            with self.assertRaisesRegex(audit.CheckError, "unsafe_output_path"):
                audit.verified_output(report, root / "different-root", ".html")
            manifest.write_text("{}", encoding="utf-8")
            with self.assertRaisesRegex(audit.CheckError, "manifest_mismatch"):
                audit.verified_output(report, root, ".html")
            output.write_text("<p>other</p>", encoding="utf-8")
            with self.assertRaisesRegex(audit.CheckError, "output_sha256_mismatch"):
                audit.verified_output(report, root, ".html")

    def test_docx_oracle_handles_invalid_zip_as_a_case_failure(self):
        with tempfile.TemporaryDirectory() as scratch:
            candidate = Path(scratch) / "broken.docx"
            candidate.write_bytes(b"PK not a package")
            with self.assertRaisesRegex(audit.CheckError, "invalid_docx_package"):
                audit.inspect_docx(candidate)

    def test_summary_keeps_baseline_rejections_and_candidate_failures_distinct(self):
        totals = audit.summarize([
            {"from": "pdf", "to": "docx", "baseline": "rejected", "candidate": "rejected"},
            {"from": "pdf", "to": "docx", "baseline": "valid", "candidate": "verification_failed"},
        ])
        self.assertEqual(totals["pdf->docx"], {
            "baseline_rejected": 1, "candidate_rejected": 1,
            "baseline_valid": 1, "candidate_verification_failed": 1,
        })

    def test_assessment_requires_all_valid_baselines_to_match_and_checks_controls(self):
        match = {"baseline": "valid", "candidate": "valid", "comparison": {"ast_equal": True}}
        rejected = {"baseline": "valid", "candidate": "rejected"}
        self.assertEqual(audit.assess([], [match], False), {
            "technical_failure_cases": 0, "exact_ast_parity": True,
        })
        self.assertEqual(audit.assess([], [match, rejected], False), {
            "technical_failure_cases": 0, "exact_ast_parity": False,
        })
        self.assertEqual(audit.assess([{"baseline": {"reason": "invalid_png_header"}}], [
            match, {"baseline": "invalid_output", "candidate": "verification_failed"},
        ], False), {"technical_failure_cases": 2, "exact_ast_parity": False})
        self.assertIsNone(audit.assess([], [], False)["exact_ast_parity"])


if __name__ == "__main__":
    unittest.main()
