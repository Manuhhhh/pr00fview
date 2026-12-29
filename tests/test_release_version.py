"""Public checks for scripts/check_release_version.py.

The CLI is the public interface: exit code plus exact stdout/stderr.
Run with: python3 -m unittest discover -s tests
"""

import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent.parent / "scripts" / "check_release_version.py"


def manifest(version):
    return f"[workspace.package]\nversion = '{version}'\n"


class CheckReleaseVersionTest(unittest.TestCase):
    def run_check(self, candidate_text, base_text, *options):
        with tempfile.TemporaryDirectory() as tmp:
            candidate = pathlib.Path(tmp, "candidate.toml")
            base = pathlib.Path(tmp, "base.toml")
            candidate.write_text(candidate_text, encoding="utf-8")
            base.write_text(base_text, encoding="utf-8")
            return subprocess.run(
                [sys.executable, str(SCRIPT), str(candidate), str(base), *options],
                capture_output=True,
                text=True,
                timeout=30,
            )

    def assert_outcome(self, candidate, base, exit_code):
        """Exit 0 = candidate > base, exit 1 = candidate <= base."""
        with self.subTest(candidate=candidate, base=base):
            result = self.run_check(manifest(candidate), manifest(base))
            self.assertEqual(result.returncode, exit_code, result.stderr)
            if exit_code == 0:
                self.assertEqual(result.stdout, f"OK: candidate {candidate} > base {base}\n")
                self.assertEqual(result.stderr, "")
            else:
                self.assertEqual(result.stdout, "")
                self.assertEqual(
                    result.stderr,
                    f"FAIL: candidate {candidate} is not greater than base {base}\n",
                )

    def assert_invalid(self, candidate_text, base_text, stderr):
        result = self.run_check(candidate_text, base_text)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertEqual(result.stderr, stderr)

    def test_expected_version_of_the_release_branch(self):
        for expected, exit_code, stderr in (
            ("0.2.0", 0, ""),
            ("0.3.0", 1, "FAIL: candidate 0.2.0 is not the expected 0.3.0\n"),
        ):
            with self.subTest(expected=expected):
                result = self.run_check(manifest("0.2.0"), manifest("0.1.0"), "--expect", expected)
                self.assertEqual(result.returncode, exit_code, result.stderr)
                self.assertEqual(result.stderr, stderr)

    def test_pass_when_candidate_is_strictly_greater(self):
        self.assert_outcome("0.2.0", "0.1.0", 0)
        self.assert_outcome("0.1.1", "0.1.0", 0)
        self.assert_outcome("1.0.0", "0.9.9", 0)
        self.assert_outcome("0.10.0", "0.9.0", 0)  # numeric, not lexical

    def test_equal_fails(self):
        self.assert_outcome("0.1.0", "0.1.0", 1)

    def test_lower_fails(self):
        self.assert_outcome("0.0.9", "0.1.0", 1)
        self.assert_outcome("0.1.0", "0.10.0", 1)

    def test_malformed_candidate_fails_closed(self):
        for bad in ["0.1", "01.0.0", "1.0.0.0", "v1.0.0", " 1.0.0", "1.0.0 ", "1.0.0-", "1.0.0-01", "1.0.0+", "1.0.0-a..b"]:
            with self.subTest(candidate=bad):
                self.assert_invalid(
                    manifest(bad),
                    manifest("0.1.0"),
                    f"ERROR: candidate version {bad!r} is not valid SemVer 2.0.0\n",
                )

    def test_malformed_base_fails_closed(self):
        self.assert_invalid(
            manifest("0.2.0"),
            manifest("0.1"),
            "ERROR: base version '0.1' is not valid SemVer 2.0.0\n",
        )

    def test_missing_version_fails_closed(self):
        self.assert_invalid(
            "[package]\nname = 'x'\n",
            manifest("0.1.0"),
            "ERROR: candidate: missing workspace.package.version\n",
        )

    def test_non_string_version_fails_closed(self):
        self.assert_invalid(
            "[workspace.package]\nversion = 1\n",
            manifest("0.1.0"),
            "ERROR: candidate: workspace.package.version must be a string\n",
        )

    def test_invalid_toml_fails_closed(self):
        result = self.run_check("[workspace.package\n", manifest("0.1.0"))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertTrue(result.stderr.startswith("ERROR: candidate: invalid TOML in "), result.stderr)

    def test_missing_file_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing = pathlib.Path(tmp, "absent.toml")
            base = pathlib.Path(tmp, "base.toml")
            base.write_text(manifest("0.1.0"), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(SCRIPT), str(missing), str(base)],
                capture_output=True,
                text=True,
                timeout=30,
            )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertEqual(
            result.stderr,
            f"ERROR: candidate: cannot read {missing}: No such file or directory\n",
        )

    def test_missing_base_file_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate = pathlib.Path(tmp, "candidate.toml")
            missing = pathlib.Path(tmp, "absent-base.toml")
            candidate.write_text(manifest("0.2.0"), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(SCRIPT), str(candidate), str(missing)],
                capture_output=True,
                text=True,
                timeout=30,
            )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertEqual(
            result.stderr,
            f"ERROR: base: cannot read {missing}: No such file or directory\n",
        )

    def test_prerelease_precedence(self):
        self.assert_outcome("1.0.0", "1.0.0-rc.1", 0)  # release > prerelease
        self.assert_outcome("1.0.0-rc.1", "1.0.0-beta.11", 0)  # alphanumeric lexical
        self.assert_outcome("1.0.0-alpha.10", "1.0.0-alpha.2", 0)  # numeric ids compare as ints
        self.assert_outcome("1.0.0-alpha.1", "1.0.0-alpha", 0)  # longer set is higher
        self.assert_outcome("1.0.0-alpha", "1.0.0-1", 0)  # numeric ids sort before alphanumeric
        self.assert_outcome("2.0.0-alpha", "1.9.9", 0)  # core version decides first
        self.assert_outcome("1.0.0-alpha", "1.0.0-alpha.1", 1)
        self.assert_outcome("1.0.0-rc.1", "1.0.0", 1)
        self.assert_outcome("1.0.0-rc.1", "1.0.0-rc.1", 1)

    def test_build_metadata_is_ignored(self):
        self.assert_outcome("1.0.0+build.2", "1.0.0+build.1", 1)
        self.assert_outcome("1.0.0+5", "1.0.0", 1)
        self.assert_outcome("1.0.0-rc.1+build.9", "1.0.0-rc.1", 1)
        self.assert_outcome("1.0.1+build", "1.0.0+zzz", 0)
        self.assert_outcome("1.0.0+001", "0.9.0+build", 0)  # build ids may have leading zeros


if __name__ == "__main__":
    unittest.main()
