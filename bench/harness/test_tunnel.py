import unittest
from unittest.mock import Mock, patch
from tunnel import Tunnel


class TunnelTests(unittest.TestCase):
    @patch("tunnel.subprocess.Popen")
    def test_borrowed_endpoint_is_never_closed(self, popen):
        with patch.object(Tunnel, "ready", return_value=True):
            with Tunnel() as tunnel:
                tunnel.check()
        popen.assert_not_called()

    @patch("tunnel.subprocess.Popen")
    def test_owned_tunnel_has_keepalive_and_is_reaped(self, popen):
        child = Mock()
        child.poll.return_value = None
        popen.return_value = child
        with patch.object(Tunnel, "ready", side_effect=[False, True]):
            with Tunnel() as tunnel:
                tunnel.check()
        args = popen.call_args.args[0]
        self.assertIn("ExitOnForwardFailure=yes", args)
        self.assertIn("ControlMaster=no", args)
        self.assertIn("ControlPath=none", args)
        self.assertIn("ServerAliveInterval=15", args)
        self.assertIn("127.0.0.1:18000:127.0.0.1:8000", args)
        child.terminate.assert_called_once()
        child.wait.assert_called_once()

    @patch("tunnel.subprocess.Popen")
    def test_failed_start_does_not_launch_a_benchmark(self, popen):
        popen.return_value.poll.return_value = 255
        with patch.object(Tunnel, "ready", return_value=False):
            with self.assertRaisesRegex(RuntimeError, "SSH tunnel failed"):
                with Tunnel():
                    self.fail("Tunnel was not ready")

    def test_tunnel_loss_reconnects_without_reclassifying_tasks(self):
        tunnel = Tunnel()
        tunnel.process = Mock()
        tunnel.process.poll.return_value = 255
        tunnel.process.returncode = 255
        with patch.object(tunnel, "__enter__", return_value=tunnel) as restart:
            tunnel.check()
        restart.assert_called_once()

    def test_failed_reconnection_is_tried_again_until_it_is_given_up(self):
        tunnel = Tunnel(give_up_after=900)
        tunnel.process = Mock()
        tunnel.process.poll.return_value = 255
        tunnel.process.returncode = 255
        with patch.object(
            tunnel, "__enter__", side_effect=RuntimeError("SSH unavailable")
        ) as restart:
            tunnel.check()
            tunnel.check()
            self.assertEqual(restart.call_count, 2)
            tunnel.give_up_after = 0
            with self.assertRaisesRegex(RuntimeError, "SSH unavailable"):
                tunnel.check()
        with patch.object(tunnel, "__enter__", return_value=tunnel):
            tunnel.check()
        self.assertIsNone(tunnel.down_since)
