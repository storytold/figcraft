"""Check the native-host guard on a Mac where Rosetta is already active."""
import subprocess
import sys
import unittest

from nightly_sign_tests import Fixture, HERE, SECRETS


class RosettaVerify(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "darwin", "requires macOS")
    def test_translated_intel_archive_is_refused_before_extraction(self):
        translated = subprocess.run(
            ["/usr/sbin/sysctl", "-in", "sysctl.proc_translated"],
            check=True, capture_output=True, text=True, timeout=5,
        )
        if translated.stdout.strip() != "1":
            self.skipTest("Start this test under Rosetta on Apple silicon.")

        fixture = Fixture(self, "x86_64")
        fixture.bundle()

        def verify(mode):
            return subprocess.run(
                ["/usr/bin/arch", mode, "/bin/bash", str(HERE / "nightly-verify.sh"),
                 "--input", str(fixture.input), "--expect", "unsigned"],
                cwd=fixture.cwd, env=fixture.env(**dict.fromkeys(SECRETS)),
                capture_output=True, text=True, timeout=180,
            )

        refused = verify("-x86_64")
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("use a native Mac matching the nightly architecture", refused.stderr)
        self.assertNotIn("ditto", [call[0] for call in fixture.calls()])
        self.assertFalse(fixture.ran.exists())

        native = verify("-arm64")
        self.assertEqual(native.returncode, 0, native.stderr)
        self.assertTrue(fixture.ran.exists())


if __name__ == "__main__":
    unittest.main()
