#!/usr/bin/env python3
"""The shared-mime-info package: FigCraft's content matches must claim only FigCraft-handled files,
never every zip on the system. Evaluates the package's <magic> rules directly; no
update-mime-database or desktop session is needed."""
import io
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PACKAGE = HERE / "ai.storyteller.figcraft.mime.xml"
NS = {"m": "http://www.freedesktop.org/standards/shared-mime-info"}
ZIP_SIGNATURE = b"PK\x03\x04"


def unescape(value):
    """The C-style escapes shared-mime-info allows in a string match (\\ooo octal, \\xhh, \\n...).
    Non-ASCII text passes through as its UTF-8 bytes."""
    return value.encode("utf-8").decode("unicode_escape").encode("latin-1")


def match_hits(match, data):
    if match.get("type") != "string":
        raise AssertionError(f"unexpected match type {match.get('type')!r}; extend the evaluator")
    value = unescape(match.get("value"))
    start, _, end = match.get("offset").partition(":")
    start = int(start)
    end = int(end) if end else start
    hit = any(data[at:at + len(value)] == value for at in range(start, end + 1))
    children = match.findall("m:match", NS)
    return hit and (not children or any(match_hits(child, data) for child in children))


def mime_types():
    return ET.parse(PACKAGE).getroot().findall("m:mime-type", NS)


def content_types(data):
    """The package's types whose magic claims these bytes, whatever the file is called."""
    return {
        mime.get("type")
        for mime in mime_types()
        for magic in mime.findall("m:magic", NS)
        if any(match_hits(match, data) for match in magic.findall("m:match", NS))
    }


def zip_bytes(*names):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name in names:
            archive.writestr(name, b"data")
    return buffer.getvalue()


class ContentMatches(unittest.TestCase):
    def test_plain_and_office_style_zips_are_not_claimed(self):
        for label, data in (
            ("empty-entry zip", ZIP_SIGNATURE + b"\0" * 64),
            ("plain zip", zip_bytes("readme.txt")),
            ("docx", zip_bytes("[Content_Types].xml", "word/document.xml")),
            ("xlsx", zip_bytes("[Content_Types].xml", "xl/workbook.xml")),
            ("jar", zip_bytes("META-INF/MANIFEST.MF", "Main.class")),
            ("apk", zip_bytes("AndroidManifest.xml", "classes.dex")),
        ):
            with self.subTest(label):
                self.assertEqual(content_types(data), set())

    def test_bare_canvas_files_are_still_recognised(self):
        self.assertEqual(content_types(b"fig-kiwi\x0f\0\0\0rest"), {"application/x-fig-design"})
        self.assertEqual(content_types(b"fig-jam.\x0f\0\0\0rest"), {"application/x-jam-board"})

    def test_xfig_drawings_are_not_claimed(self):
        self.assertEqual(content_types(b"#FIG 3.2  Produced by xfig\n"), set())

    def test_no_top_level_match_is_the_bare_zip_signature(self):
        for mime in mime_types():
            for match in mime.findall("m:magic/m:match", NS):
                with self.subTest(mime.get("type")):
                    bare_zip = unescape(match.get("value")) == ZIP_SIGNATURE
                    self.assertFalse(bare_zip and not match.findall("m:match", NS))


class ZipBasedTypes(unittest.TestCase):
    def test_zip_based_types_are_sub_classes_of_zip(self):
        # A zip-based .fig, .jam or .sketch is claimed by its extension; being a sub-class of
        # application/zip keeps that glob answer when content sniffing finds a zip.
        parents = {
            mime.get("type"): {sub.get("type") for sub in mime.findall("m:sub-class-of", NS)}
            for mime in mime_types()
        }
        for name in ("application/x-fig-design", "application/x-jam-board", "application/x-sketch"):
            with self.subTest(name):
                self.assertIn("application/zip", parents[name])


if __name__ == "__main__":
    unittest.main(verbosity=2)
