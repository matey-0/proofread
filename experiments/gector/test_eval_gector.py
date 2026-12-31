import http.server
import json
import pathlib
import threading
import unittest

import eval_gector


class GectorHarnessTests(unittest.TestCase):
    def test_split_sentences_and_alignment(self) -> None:
        orig = "First sentence. Second sentence.\n\nThird sentence."
        rev = "First sentence. Second fixed sentence.\n\nThird sentence."
        self.assertEqual(
            eval_gector.split_sentences(orig),
            ["First sentence.", "Second sentence.", "Third sentence."],
        )
        self.assertEqual(
            eval_gector.align_changed_sentence_indices(orig, rev),
            {1},
        )

    def test_mock_adapter_and_report_formatting(self) -> None:
        short = eval_gector.evaluate_short_cases(eval_gector.predict_mock)
        self.assertGreaterEqual(short["tp"], 5)
        self.assertEqual(short["fp"], 0)

        long_rep = eval_gector.evaluate_long_sample("gadfly", eval_gector.predict_mock)
        self.assertEqual(long_rep.flagged_sentences, 0)
        self.assertEqual(long_rep.gemma_recall, 1.0)

        md = eval_gector.format_markdown_report(short, [long_rep])
        self.assertIn("Stage 9 Track B", md)
        self.assertIn("`gadfly.txt`", md)

    def test_http_adapter_talks_to_local_server(self) -> None:
        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                body = json.loads(self.rfile.read(length).decode("utf-8"))
                sents = body["sentences"]
                resp = {
                    "results": [
                        {
                            "sentence": s,
                            "corrected": s.replace("teh", "the"),
                            "changed": "teh" in s,
                        }
                        for s in sents
                    ]
                }
                encoded = json.dumps(resp).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(encoded)))
                self.end_headers()
                self.wfile.write(encoded)

            def log_message(self, format: str, *args: object) -> None:
                return

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        port = server.server_address[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            preds = eval_gector.predict_http(
                f"http://127.0.0.1:{port}/check",
                ["This is teh best.", "Clean sentence."],
            )
            self.assertEqual(len(preds), 2)
            self.assertTrue(preds[0].changed)
            self.assertEqual(preds[0].corrected, "This is the best.")
            self.assertFalse(preds[1].changed)
        finally:
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    unittest.main()
