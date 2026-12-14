import io
import unittest
from collections import Counter
from contextlib import redirect_stdout

from conformance_report import report


def render(*records):
    data = {
        "suite": "cpython-full",
        "cpython_tag": "v3.14.0",
        "summary": dict(Counter(r["status"] for r in records)),
        "records": records,
    }
    with redirect_stdout(io.StringIO()) as out:
        report(data)
    return out.getvalue()


class ReportTests(unittest.TestCase):
    def test_no_comparison(self):
        with self.assertRaises(ValueError):
            render()
        with self.assertRaises(ValueError):
            render({"module": "test.test_os", "status": "unsupported",
                    "detail": "oracle: timed out after 120s"})

    def test_malformed_scoreboard(self):
        good = {"module": "test.test_bool", "status": "match"}
        for data in (
            [],
            {},
            {"suite": "cpython-full", "summary": {}, "records": []},
            {"suite": "cpython-full", "cpython_tag": "v3.14.0", "summary": {}, "records": {}},
            {"suite": "cpython-full", "cpython_tag": "v3.14.0", "summary": {"match": 1},
             "records": [{"status": "match"}]},
            {"suite": "cpython-full", "cpython_tag": "v3.14.0", "summary": {"match": 1},
             "records": [good, "x"]},
        ):
            with self.subTest(data=data), self.assertRaisesRegex(ValueError, "malformed"):
                with redirect_stdout(io.StringIO()):
                    report(data)

    def test_nested_import_error(self):
        text = render({
            "module": "test.test_bool", "status": "fail",
            "detail": "ImportError: failed to execute source module 'test.test_bool': "
                      "ImportError: failed to execute source module 'test.support.os_helper': "
                      "UnicodeDecodeError: invalid start byte",
        })
        self.assertIn("`test.support.os_helper` | `UnicodeDecodeError` | 1", text)

    def test_triage(self):
        text = render(
            {"module": "test.test_io", "status": "pass"},
            {"module": "test.test_os", "status": "fail", "detail": "pon timed out"},
            {"module": "test.test_ssl", "status": "fail", "detail": "ImportError: missing"},
            {"module": "test.test_gc", "status": "fail", "detail": "killed by a signal"},
            {"module": "test.test_import", "status": "unsupported"},
        )
        self.assertIn("Crash | 1", text)
        self.assertIn("Timeout | 1", text)
        self.assertIn("Imports | 2", text)
        self.assertLess(text.index("Imports"), text.index("Crash"))
