"""Run with python3 packaging/web/package_site_tests.py."""

import base64
import gzip
import hashlib
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from package_site import package_site


class PackageSiteTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.site = Path(directory.name)
        self.wasm = self.site / "figcraft-web-test_bg.wasm"
        self.raw = bytes(range(256)) * 32
        self.wasm.write_bytes(self.raw)
        self.index = self.site / "index.html"
        self.index.write_text(
            f'<link rel="preload" href="./{self.wasm.name}" integrity="sha384-old" as="fetch">'
            f"<script type=\"module\">await init({{ module_or_path: './{self.wasm.name}' }});</script>",
            encoding="utf-8",
        )

    def test_oversize_module_round_trips_and_both_requests_use_the_packed_digest(self):
        script = Path(__file__).resolve().with_name("package_site.py")
        subprocess.run([sys.executable, str(script), str(len(self.raw) // 2)], cwd=self.site, check=True)
        packed, = self.site.glob("*.wasm.bin")
        payload = packed.read_bytes()
        self.assertEqual(gzip.decompress(payload), self.raw)
        self.assertFalse(self.wasm.exists())
        html = self.index.read_text(encoding="utf-8")
        self.assertNotIn(self.wasm.name, html)
        digest = base64.b64encode(hashlib.sha384(payload).digest()).decode("ascii")
        self.assertEqual(html.count(f"./{packed.name}"), 2)
        self.assertEqual(html.count(f"sha384-{digest}"), 2)

    def test_unrecognized_startup_fails_before_removing_module(self):
        self.index.write_text("<html></html>", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Trunk"):
            package_site(self.site, len(self.raw))
        self.assertTrue(self.wasm.exists())

    def test_limit_also_applies_to_nested_assets(self):
        snippets = self.site / "snippets"
        snippets.mkdir()
        (snippets / "large.js").write_bytes(self.raw)
        with self.assertRaisesRegex(ValueError, "large.js"):
            package_site(self.site, len(self.raw) // 2)

    def test_packed_module_must_fit(self):
        self.wasm.write_bytes(hashlib.shake_256(b"test").digest(len(self.raw)))
        with self.assertRaisesRegex(ValueError, "wasm.bin"):
            package_site(self.site, len(self.raw) // 2)


if __name__ == "__main__":
    unittest.main()
