"""Tests for tools/crate_licences.py."""

from __future__ import annotations

import crate_licences


def _metadata(tmp_path):
    def package(name, files, licence="MIT"):
        folder = tmp_path / name
        folder.mkdir()
        for file, text in files.items():
            (folder / file).write_text(text)
        return {
            "id": name,
            "name": name,
            "version": "1.0.0",
            "license": licence,
            "license_file": None,
            "repository": None,
            "manifest_path": str(folder / "Cargo.toml"),
        }

    def dep(name, kind):
        return {"pkg": name, "dep_kinds": [{"kind": kind, "target": None}]}

    return {
        "packages": [
            package("bridge", {"LICENSE": "the bridge"}),
            package("b", {"LICENSE-MIT": "same text", "README.md": "no licence"}),
            package("a", {"COPYING": "same text\n", "NOTICE": "a notice"}),
            package("bare", {}, "Apache-2.0"),
            package("tests-only", {"LICENSE": "tests"}),
        ],
        "resolve": {
            "root": "bridge",
            "nodes": [
                {"id": "bridge", "deps": [dep("b", None), dep("tests-only", "dev")]},
                {"id": "b", "deps": [dep("a", None), dep("bare", None)]},
                {"id": "a", "deps": []},
                {"id": "bare", "deps": []},
                {"id": "tests-only", "deps": []},
            ],
        },
    }


def test_each_crate_of_the_program_has_its_text_one_time(tmp_path):
    packages = crate_licences.crates_in_program(_metadata(tmp_path))
    assert [p["name"] for p in packages] == ["a", "b", "bare"]
    text = crate_licences.render(packages)
    assert text.count("same text") == 1
    assert "a 1.0.0, b 1.0.0" in text
    assert "a notice" in text
    assert "- bare 1.0.0: Apache-2.0 (the crate has no licence file)" in text
    assert "no licence\n" not in text and "the bridge" not in text
