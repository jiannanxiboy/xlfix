"""Run with python -m unittest discover -s tools/experiments/names -p test_hidden_text.py."""
import base64
import gzip
import unittest
from audit_hidden_text import check_series, documents


def encode(payload):
    return base64.b64encode(payload).decode("ascii")


class ContentTests(unittest.TestCase):
    def test_series_exclusions(self):
        def rows(values):
            return [(str(i), True, value) for i, value in enumerate(values)]
        check_series(rows([f"A{i}bcD" for i in range(8)]))
        for values in (
            [f"abc{i}" for i in range(8)],  # canonical Base64
            [f"Code{i}" for i in range(7)] + ["Code2"],
            [f"Code{i}" for i in range(1, 10) if i != 5],
            [f"Code0{i}" for i in range(8)],
            [f"https://host/{i}" for i in range(8)],
        ):
            with self.assertRaises(ValueError):
                check_series(rows(values))

    def test_recover_split_xml_and_validate_short_tail(self):
        data = b"<settings><entry>example</entry></settings>"
        raw = len(data).to_bytes(4, "little") + gzip.compress(data, mtime=0)
        chunks = [encode(raw[i:i+15]) for i in range(0, len(raw), 15)]
        values = [chunks[0], "note with spaces", chunks[-1], *chunks[1:-1]]
        docs, unresolved = documents(values)
        self.assertEqual(unresolved, set())
        self.assertEqual(len(docs), 1)
        ids, body = docs[0]
        self.assertEqual(body, data)
        self.assertEqual(set(ids), set(range(len(values))) - {1})

    def test_damaged_or_wrong_length_is_not_verified(self):
        raw = gzip.compress(b'{"a":1}', mtime=0)
        for data in [raw[:-1], raw + b"garbage", b"\x01\0\0\0" + raw, gzip.compress(b"unstructured")]:
            self.assertEqual(documents([encode(data)]), ([], {0}))

    def test_short_value_is_ambiguous(self):
        # The same bytes can represent a user value or an application setting.
        self.assertEqual(documents(["A123", "test", "1234", "true"]), ([], set()))
        docs, unresolved = documents(['{"id":5}', '<settings/>', encode(gzip.compress(b'[1,2]'))])
        self.assertEqual(unresolved, set())
        self.assertEqual([body for _, body in docs], [b'{"id":5}', b'<settings/>', b'[1,2]'])
