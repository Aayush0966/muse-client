import json
from pathlib import Path
import socket
import tempfile
import threading
import unittest

import muse_browser as bridge


class BrowserBridgeTest(unittest.TestCase):
    def request(self, response):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "test.sock"
            with socket.socket(socket.AF_UNIX) as listener:
                listener.bind(str(path))
                listener.listen()
                listener.settimeout(2)
                received = []
                def serve():
                    conn, _ = listener.accept()
                    with conn, conn.makefile("rb") as reader:
                        received.append(reader.read())
                        conn.sendall(json.dumps(response).encode() + b"\n")
                with_worker = threading.Thread(target=serve)
                with_worker.start()
                result = bridge.browser_command(path, bridge.TOOL, {})
                with_worker.join(timeout=3)
                self.assertEqual(received, [b"get_active_tab\n"])
                return result

    def test_only_passes_the_public_origin(self):
        payload = {"ok": True, "payload": {"origin": "https://example.com"}}
        self.assertEqual(self.request(payload), payload)
        payload["payload"]["title"] = "unexpected data"
        self.assertFalse(self.request(payload)["ok"])

    def test_arbitrary_command_or_arguments_are_rejected_before_ipc(self):
        path = Path("/not/a/socket")
        for name, args in (("system.run", {}), ("file.read", {}), (bridge.TOOL, {"url": "https://example.com"})):
            self.assertIn("Only get_active_tab", bridge.browser_command(path, name, args)["error"])

    def test_failure_does_not_forward_unexpected_data(self):
        error = self.request({"ok": False, "error": "some private string"})
        self.assertFalse(error["ok"])
        self.assertNotIn("private", error["error"])


if __name__ == "__main__":
    unittest.main()
