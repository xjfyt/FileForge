"""Temporary-repository negative controls; no fixture edits to the real docs."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "check_docs.py"
SPEC = importlib.util.spec_from_file_location("check_docs", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class IntegrityTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def check(self, expected=None):
        return MODULE.check(self.root, {} if expected is None else expected)[0]

    def test_swapped_files_have_exact_heading_errors(self):
        self.write("a.md", "# Beta\n\nBeta body\n")
        self.write("b.md", "# Alpha\n\nAlpha body\n")
        self.assertEqual(self.check({"a.md": "Alpha", "b.md": "Beta"}), [
            "a.md: expected first heading 'Alpha', found 'Beta'",
            "b.md: expected first heading 'Beta', found 'Alpha'",
        ])

    def test_duplicate_even_with_changed_title_and_whitespace(self):
        body = "Important contract details must never be overwritten. " * 8
        self.write("a.md", "# Alpha\n\n" + body)
        self.write("b.md", "# Beta\n\n" + body.replace(" ", "\n"))
        self.assertEqual(self.check(), ["b.md: duplicate substantive body of a.md"])

    def test_tiny_placeholders_are_not_substantive_duplicates(self):
        self.write("a.md", "# Alpha\nTODO\n")
        self.write("b.md", "# Beta\nTODO\n")
        self.assertEqual(self.check(), [])

    def test_missing_link_exact_diagnostic(self):
        self.write("docs/a.md", "# Alpha\n\n[missing](missing.md)\n")
        self.assertEqual(self.check(), ["docs/a.md:3: missing local link target: 'missing.md'"])

    def test_broken_fragment(self):
        self.write("a.md", "# Alpha\n[bad](#missing)\n")
        self.assertEqual(self.check(), ["a.md:2: missing Markdown heading anchor: '#missing'"])

    def test_relative_links_unicode_anchors_and_duplicate_heading(self):
        self.write("docs/a.md", "# Alpha\n[ok](../b.md#输入-sha-256)\n[second](../b.md#repeat-1)\n")
        self.write("b.md", "# 输入 SHA-256\n## Repeat\n## Repeat\n")
        self.assertEqual(self.check(), [])

    def test_heading_slug_collisions_use_unique_final_slugs(self):
        self.write("a.md", "# X\n## Foo\n## Foo\n## Foo-1\n[ok](#foo-1-1)\n")
        self.assertEqual(self.check(), [])

    def test_example_and_comment_ids_do_not_create_anchors(self):
        self.write("a.md", '# X\n```html\n<div id="not-real"></div>\n```\n<!-- <a name="hidden"></a> -->\n`<b id="inline"></b>`\n[bad](#not-real)\n[bad](#hidden)\n[bad](#inline)\n')
        self.assertEqual(self.check(), [
            "a.md:7: missing Markdown heading anchor: '#not-real'",
            "a.md:8: missing Markdown heading anchor: '#hidden'",
            "a.md:9: missing Markdown heading anchor: '#inline'",
        ])

    def test_explicit_html_anchors_still_work(self):
        self.write("a.md", '# X\n<a id="real"></a>\n<a name="legacy"></a>\n[ok](#real)\n[ok](#legacy)\n')
        self.assertEqual(self.check(), [])

    def test_percent_encoded_angle_and_parenthesized_paths(self):
        self.write("a.md", '# Alpha\n[one](space%20name.md "title")\n[two](<space name.md>)\n![image](thing(1).png)\n')
        self.write("space name.md", "# Target\n")
        self.write("thing(1).png", "fixture")
        self.assertEqual(self.check(), [])

    def test_reference_definition_targets_are_checked(self):
        self.write("a.md", "# Alpha\n[full][ref]\n[ref][]\n\n[ref]: missing.md\n")
        self.assertEqual(self.check(), [
            "a.md:2: missing local link target: 'missing.md'",
            "a.md:3: missing local link target: 'missing.md'",
            "a.md:5: missing local link target: 'missing.md'",
        ])

    def test_code_comments_and_remote_links_ignored(self):
        self.write("a.md", "# Alpha\n`[ignore](missing.md)`\n```md\n[ignore](missing.md)\n```\n~~~\n[ignore](missing.md)\n~~~\n<!-- [ignore](missing.md) -->\n[remote](https://example.test/missing)\n[email](mailto:a@example.test)\n")
        self.assertEqual(self.check(), [])

    def test_repository_escape_rejected(self):
        self.write("a.md", "# Alpha\n[escape](../outside.md)\n")
        self.assertEqual(self.check(), ["a.md:2: local link escapes repository: '../outside.md'"])

    def test_missing_required_document(self):
        self.assertEqual(self.check({"missing.md": "Missing"}), ["missing.md: required document is missing or unreadable"])

    def test_invalid_utf8_fails_cleanly(self):
        (self.root / "a.md").write_bytes(b"\xff")
        self.assertEqual(self.check(), ["a.md: cannot read UTF-8 Markdown (UnicodeDecodeError)"])

    def test_target_directories_excluded(self):
        self.write("target/generated.md", "[bad](missing.md)")
        self.assertEqual(self.check(), [])

    def test_cli_optimized_exit_status_and_read_only_behavior(self):
        for name, title in MODULE.EXPECTED_HEADINGS.items():
            self.write(name, f"# {title}\nUnique {name}\n")
        good = subprocess.run([sys.executable, "-O", str(SCRIPT), "--root", str(self.root)], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertIn("Documentation integrity passed", good.stdout)
        self.write("extra.md", "# Extra\n[broken](absent.md)\n")
        before = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        bad = subprocess.run([sys.executable, "-O", str(SCRIPT), "--root", str(self.root)], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(bad.returncode, 1)
        self.assertIn("extra.md:2: missing local link target: 'absent.md'", bad.stderr)
        after = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.assertEqual(before, after)


if __name__ == "__main__":
    unittest.main()
