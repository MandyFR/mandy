import contextlib
import io
import os
import tempfile
import unittest

import draws_beside_fps as tool


def line(second, fps, draws, colour=""):
    minute, second = divmod(second, 60)
    return "%s2026-01-01T12:%02d:%02d.500Z  INFO gpu::host: %g fps, %g ms/frame (1.5 ms preparing), %d draws/frame; dropped\n" % (
        colour, minute, second, fps, 1000 / fps, draws)


class DrawsBesideFps(unittest.TestCase):
    def test_reports_begin_where_they_are_told_to(self):
        lines = [line(0, 60, 100), "no time here 5 fps, 1 ms/frame 2 draws/frame\n", "2026-01-01T12:00:03.500Z the road starts\n",
                 line(5, 30, 4000, "\x1b[2m")]
        self.assertEqual(tool.reports(lines), [(0.0, 60.0, 100), (5.0, 30.0, 4000)])
        self.assertEqual(tool.reports(lines, "the road starts"), [(2.0, 30.0, 4000)])
        self.assertEqual(tool.reports(lines, "never said"), [])

    def test_the_last_seconds_and_the_first(self):
        found = [(float(s), 30.0, 10) for s in range(0, 50, 5)]
        self.assertEqual([r[0] for r in tool.window(found, last=10)], [0.0, 5.0, 10.0])
        self.assertEqual([r[0] for r in tool.window(found, length=10)], [0.0, 5.0, 10.0])
        self.assertEqual(tool.window([], last=10), [])

    def test_a_report_weighs_its_frames(self):
        fps, draws = tool.mean([(0, 10.0, 1000), (5, 30.0, 2000)])
        self.assertEqual((fps, draws), (20.0, 1750.0))
        self.assertIsNone(tool.mean([]))

    def test_a_slice_that_draws_less_is_marked(self):
        with tempfile.TemporaryDirectory() as folder:
            logs = []
            for name, late in (("one.log", 7600), ("two.log", 5800)):
                logs.append(os.path.join(folder, name))
                with open(logs[-1], "w", encoding="utf-8") as out:
                    out.writelines(line(s, 25, 6900 if s < 30 else late) for s in range(0, 60, 5))
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                self.assertEqual(tool.main(logs), 0)
            rows = said.getvalue().splitlines()
            self.assertEqual(len(rows), 4)
            self.assertNotIn("<-", rows[1])
            self.assertIn("24 % apart", rows[2])
            self.assertIn("one.log", rows[0])

    def test_a_log_without_reports_is_said(self):
        with tempfile.TemporaryDirectory() as folder:
            log = os.path.join(folder, "empty.log")
            open(log, "w", encoding="utf-8").close()
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(tool.main([log]), 1)


if __name__ == "__main__":
    unittest.main()
