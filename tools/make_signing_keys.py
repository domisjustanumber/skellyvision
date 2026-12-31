"""Make the keys that sign the update bundles of the LuckFox Aura image.

    uv run python tools/make_signing_keys.py FOLDER [--github]

There are two levels. The root signs only signing certificates, and each device trusts the root. The
signing key signs the bundles. You can replace the signing key with no change on the devices. You
cannot replace the root of a device that takes no update. The files:

- `root-private.pem`: the private key and the certificate of the root. Keep it in a password manager
  only. Delete the file after that.
- `root.pem`: the certificate of the root. It goes into the image. It is not secret.
- `key.pem` and `cert.pem`: the signing key and its certificate.

When FOLDER has only `root-private.pem`, the tool makes a new signing key for that root.
`--github` puts the last three files in the secrets of the GitHub repository, with the `gh` program.
The tool needs OpenSSL. It also finds the one of Git for Windows.
"""

from __future__ import annotations

import argparse
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# The secret of each file. The job `aura` of binaries.yml reads them.
SECRETS = {"AURA_RAUC_ROOT": "root.pem", "AURA_RAUC_CERT": "cert.pem", "AURA_RAUC_KEY": "key.pem"}
# A date does not stop a stolen key, because the signer writes the signing time. So the dates are long.
ROOT_DAYS, SIGNING_DAYS = "10950", "3650"
CONFIG = """
[req]
distinguished_name = name
[name]
[root]
basicConstraints = critical, CA:TRUE, pathlen:0
keyUsage = critical, keyCertSign, cRLSign
subjectKeyIdentifier = hash
[signing]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid
"""


class KeyToolError(Exception):
    """A problem that the user can correct."""


def openssl_program() -> str:
    if found := shutil.which("openssl"):
        return found
    if git := shutil.which("git"):
        for folder in Path(git).resolve().parents:
            for part in ("mingw64/bin", "usr/bin"):
                if (program := folder / part / "openssl.exe").is_file():
                    return str(program)
    raise KeyToolError("install OpenSSL first")


def openssl(*command: str | Path) -> None:
    result = subprocess.run([openssl_program(), *command], capture_output=True, text=True)
    if result.returncode:
        raise KeyToolError(f"openssl {command[0]}: {result.stderr.strip()}")


def check(folder: Path) -> None:
    """Stop when the root did not sign the signing certificate. A device refuses such a bundle."""
    openssl("verify", "-CAfile", folder / "root.pem", folder / "cert.pem")


def make(folder: Path, kind: str) -> None:
    """Make the signing key, and the root when `folder` has none. `kind` is in the names."""
    if present := [n for n in ("key.pem", "cert.pem") if (folder / n).exists()]:
        raise KeyToolError(f"{folder} already has {' and '.join(present)}")
    private, root = folder / "root-private.pem", folder / "root.pem"
    if root.exists() and not private.exists():
        raise KeyToolError(f"{folder} has root.pem but no root-private.pem")
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    new_key = ("genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-384", "-out")
    name = f"/O=SkellyVision/CN=SkellyVision {kind}"
    with tempfile.TemporaryDirectory(dir=folder) as temporary:
        work = Path(temporary)
        config, request = work / "config", work / "request"
        config.write_text(CONFIG)
        if not private.exists():
            key, cert = work / "root-key", work / "root-cert"
            openssl(*new_key, key)
            ask = ("req", "-x509", "-new", "-config", config, "-extensions", "root")
            openssl(*ask, "-key", key, "-days", ROOT_DAYS, "-subj", f"{name} root", "-out", cert)
            private.touch(mode=0o600)
            private.write_text(key.read_text() + cert.read_text())
        openssl("x509", "-in", private, "-out", root)
        key, cert = work / "key.pem", work / "cert.pem"
        openssl(*new_key, key)
        subject = f"{name} signing"
        openssl("req", "-new", "-config", config, "-key", key, "-subj", subject, "-out", request)
        sign = ("x509", "-req", "-in", request, "-CA", private, "-CAkey", private)
        serial = f"0x{secrets.token_hex(16)}"
        extensions = ("-extfile", config, "-extensions", "signing")
        openssl(*sign, "-set_serial", serial, "-days", SIGNING_DAYS, *extensions, "-out", cert)
        key.chmod(0o600)
        key.replace(folder / "key.pem")
        cert.replace(folder / "cert.pem")
    check(folder)


def send_to_github(folder: Path) -> None:
    for secret, name in SECRETS.items():
        text = (folder / name).read_text()
        subprocess.run(["gh", "secret", "set", secret], cwd=ROOT, input=text, text=True, check=True)


def main(arguments: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("folder", type=Path)
    parser.add_argument("--github", action="store_true", help="set the secrets of the repository")
    args = parser.parse_args(arguments)
    folder = args.folder.resolve()
    try:
        if folder.is_relative_to(ROOT):
            raise KeyToolError("the folder must be outside the repository")
        # A second run with --github sends the keys of the first run again.
        if not (args.github and all((folder / name).is_file() for name in SECRETS.values())):
            make(folder, "release")
            print(f"The keys are in {folder}")
        check(folder)
        if args.github:
            send_to_github(folder)
            print("GitHub has the signing key and the two certificates")
    except (KeyToolError, OSError, subprocess.CalledProcessError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    if (private := folder / "root-private.pem").exists():
        print(f"Now save {private} in your password manager. Then delete that file.")
        print("If you lose it, you cannot replace the signing key. Nobody can make it again.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
