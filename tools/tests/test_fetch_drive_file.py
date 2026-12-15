"""Tests for tools/fetch_drive_file.py."""

from __future__ import annotations

import hashlib
import io
import urllib.parse

import fetch_drive_file as fdf
import pytest

CONFIRM_PAGE = """<!DOCTYPE html><html><head><title>Google Drive - Virus scan warning</title>
<style>.x{color:red}</style></head><body>
<p>Google Drive can't scan this file for viruses.</p>
<form id="download-form" action="https://drive.usercontent.google.com/download" method="get">
<input type="submit" value="Download anyway"/>
<input type="hidden" name="id" value="FILEID_abcdefghij">
<input type="hidden" name="export" value="download">
<input type="hidden" name="confirm" value="t">
<input type="hidden" name="uuid" value="1234&amp;5678">
</form></body></html>"""

QUOTA_PAGE = """<!DOCTYPE html><html><body><script>var a = 1;</script>
<p>Sorry, you can't view or download this file at this time.</p>
<p>Too many users have viewed or downloaded this file recently.</p></body></html>"""


class FakeResponse(io.BytesIO):
    def __init__(self, body: bytes, content_type: str):
        super().__init__(body)
        self.headers = {"Content-Type": content_type}

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


class FakeOpener:
    def __init__(self, responses):
        self.responses = list(responses)
        self.urls: list[str] = []

    def open(self, url, timeout=None):
        self.urls.append(url)
        return self.responses.pop(0)


def _html(page: str) -> FakeResponse:
    return FakeResponse(page.encode(), "text/html; charset=utf-8")


def _file(data: bytes) -> FakeResponse:
    return FakeResponse(data, "application/octet-stream")


def test_form_fields_reads_hidden_inputs_only():
    fields = fdf.form_fields(CONFIRM_PAGE)
    assert fields == {
        "id": "FILEID_abcdefghij",
        "export": "download",
        "confirm": "t",
        "uuid": "1234&5678",
    }


def test_page_text_drops_tags_scripts_and_styles():
    text = fdf.page_text(QUOTA_PAGE)
    assert text.startswith("Sorry, you can't view or download")
    assert "var a" not in text
    assert "<p>" not in text


def test_confirm_url_uses_form_fields_and_id():
    url = fdf.confirm_url("FILEID_abcdefghij", {"uuid": "u1", "confirm": "t"})
    query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
    assert query == {
        "uuid": "u1",
        "confirm": "t",
        "id": "FILEID_abcdefghij",
        "export": "download",
    }


def test_small_file_comes_at_once(tmp_path):
    data = b"\x1f\x8b small archive"
    opener = FakeOpener([_file(data)])
    out = tmp_path / "sdk.tar.gz"
    fdf.fetch("FILEID_abcdefghij", out, hashlib.sha256(data).hexdigest(), opener=opener)
    assert out.read_bytes() == data
    assert len(opener.urls) == 1


def test_confirm_page_then_file(tmp_path):
    data = b"\x1f\x8b" + bytes(range(256)) * 9000
    opener = FakeOpener([_html(CONFIRM_PAGE), _file(data)])
    out = tmp_path / "sdk.tar.gz"
    fdf.fetch(
        "FILEID_abcdefghij",
        out,
        hashlib.sha256(data).hexdigest().upper(),
        opener=opener,
    )
    assert out.read_bytes() == data
    assert "uuid=1234%265678" in opener.urls[1]
    assert not (tmp_path / "sdk.tar.gz.part").exists()


def test_page_without_form_stops_with_its_text(tmp_path):
    opener = FakeOpener([_html(QUOTA_PAGE)])
    with pytest.raises(fdf.DriveError, match="Too many users"):
        fdf.fetch("FILEID_abcdefghij", tmp_path / "x", "0" * 64, opener=opener)


def test_second_page_stops(tmp_path):
    opener = FakeOpener([_html(CONFIRM_PAGE), _html(QUOTA_PAGE)])
    with pytest.raises(fdf.DriveError, match="Sorry"):
        fdf.fetch("FILEID_abcdefghij", tmp_path / "x", "0" * 64, opener=opener)


def test_html_without_content_type_is_a_page(tmp_path):
    opener = FakeOpener([FakeResponse(QUOTA_PAGE.encode(), "application/octet-stream")])
    with pytest.raises(fdf.DriveError):
        fdf.fetch("FILEID_abcdefghij", tmp_path / "x", "0" * 64, opener=opener)


def test_wrong_sha256_keeps_no_file(tmp_path):
    opener = FakeOpener([_file(b"data")])
    out = tmp_path / "x"
    with pytest.raises(fdf.DriveError, match="SHA-256"):
        fdf.fetch("FILEID_abcdefghij", out, "0" * 64, opener=opener)
    assert not out.exists()
    assert not (tmp_path / "x.part").exists()


@pytest.mark.parametrize(
    "bad", ["", "short", "has/slash_abcdefghij", "a b c d e f g h i j k"]
)
def test_bad_id_stops_before_a_request(tmp_path, bad):
    opener = FakeOpener([])
    with pytest.raises(fdf.DriveError, match="not a Drive file ID"):
        fdf.fetch(bad, tmp_path / "x", "0" * 64, opener=opener)
    assert opener.urls == []
