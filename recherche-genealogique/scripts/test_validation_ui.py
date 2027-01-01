#!/usr/bin/env python3
"""Tests of the local validation interface: choice of the port."""
import sys
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import validation_ui  # noqa: E402


class PortTest(unittest.TestCase):
    def open(self, port=None):
        server = validation_ui.open_server(port, BaseHTTPRequestHandler)
        self.addCleanup(server.server_close)
        return server.server_address[1]

    def test_two_interfaces_get_two_ports(self):
        first, second = self.open(), self.open()
        self.assertNotEqual(first, second)
        self.assertNotIn(8765, (first, second))

    def test_a_requested_port_already_used_is_refused(self):
        busy = self.open(0)
        with self.assertRaises(OSError):
            self.open(busy)


if __name__ == "__main__":
    unittest.main()
