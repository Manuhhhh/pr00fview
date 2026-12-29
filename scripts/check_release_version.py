#!/usr/bin/env python3
"""Fail unless the candidate workspace version is strictly greater than the base.

Usage: check_release_version.py CANDIDATE_TOML BASE_TOML [--expect VERSION]

Reads [workspace.package] version from both manifests. Versions must be strict
SemVer 2.0.0; precedence follows section 11 and build metadata is ignored.

Exit codes:
  0  candidate > base
  1  candidate <= base, or not the version given with --expect
  2  missing, unreadable, or invalid input (fail closed)

Standard library only (tomllib needs Python 3.11+).
"""

import argparse
import re
import sys
import tomllib

# Numeric identifier: no leading zeros. Alphanumeric prerelease identifier must
# contain a letter or hyphen. Build identifiers may have leading zeros.
_NUMERIC = r"0|[1-9][0-9]*"
_PRE_ID = rf"{_NUMERIC}|[0-9]*[A-Za-z-][0-9A-Za-z-]*"
_SEMVER = re.compile(
    rf"(?P<major>{_NUMERIC})\.(?P<minor>{_NUMERIC})\.(?P<patch>{_NUMERIC})"
    rf"(?:-(?P<pre>(?:{_PRE_ID})(?:\.(?:{_PRE_ID}))*))?"
    rf"(?:\+(?P<build>[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?"
)


def _pre_identifier_key(identifier):
    # Numeric identifiers compare as integers and sort before alphanumeric ones.
    if identifier.isdigit():
        return (0, int(identifier))
    return (1, identifier)


def precedence_key(value):
    """Return a comparable key for a SemVer string, or None if malformed."""
    match = _SEMVER.fullmatch(value)
    if match is None:
        return None
    core = (int(match["major"]), int(match["minor"]), int(match["patch"]))
    pre = match["pre"]
    if pre is None:
        # A release sorts above any prerelease with the same core version.
        return core + (1, ())
    return core + (0, tuple(_pre_identifier_key(part) for part in pre.split(".")))


def fail(code, message):
    print(message, file=sys.stderr)
    sys.exit(code)


def read_version(path, label):
    try:
        with open(path, "rb") as handle:
            data = tomllib.load(handle)
    except OSError as exc:
        fail(2, f"ERROR: {label}: cannot read {path}: {exc.strerror}")
    except tomllib.TOMLDecodeError as exc:
        fail(2, f"ERROR: {label}: invalid TOML in {path}: {exc}")
    try:
        value = data["workspace"]["package"]["version"]
    except (KeyError, TypeError):
        fail(2, f"ERROR: {label}: missing workspace.package.version")
    if not isinstance(value, str):
        fail(2, f"ERROR: {label}: workspace.package.version must be a string")
    return value


def parse_or_fail(value, label):
    key = precedence_key(value)
    if key is None:
        fail(2, f"ERROR: {label} version {value!r} is not valid SemVer 2.0.0")
    return key


def main(argv=None):
    parser = argparse.ArgumentParser(description="Check that the candidate version is strictly greater than the base.")
    parser.add_argument("candidate", help="Cargo.toml with the proposed version")
    parser.add_argument("base", help="Cargo.toml of the latest published release")
    parser.add_argument("--expect", help="version the candidate must be, as in release/<version>")
    args = parser.parse_args(argv)

    candidate_value = read_version(args.candidate, "candidate")
    base_value = read_version(args.base, "base")
    candidate_key = parse_or_fail(candidate_value, "candidate")
    base_key = parse_or_fail(base_value, "base")

    if args.expect is not None and candidate_value != args.expect:
        fail(1, f"FAIL: candidate {candidate_value} is not the expected {args.expect}")

    if candidate_key > base_key:
        print(f"OK: candidate {candidate_value} > base {base_value}")
        return 0
    fail(1, f"FAIL: candidate {candidate_value} is not greater than base {base_value}")


if __name__ == "__main__":
    sys.exit(main())
