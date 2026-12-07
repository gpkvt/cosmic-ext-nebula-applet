import importlib.util
import os
from pathlib import Path
import tempfile
import subprocess
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "restart_applet", Path(__file__).resolve().parents[1] / "scripts/restart-applet.py"
)
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class RestartTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.uid = os.getuid()
        self.target = "/usr/local/bin/cosmic-ext-nebula-applet"
        self.proc = self.root / "123"
        self.parent = self.root / "100"
        self.proc.mkdir()
        self.parent.mkdir()
        (self.proc / "exe").symlink_to(self.target + " (deleted)")
        (self.proc / "cmdline").write_bytes(b"cosmic-ext-nebula-applet\0")
        (self.proc / "status").write_text("PPid:\t100\n")
        (self.parent / "exe").symlink_to("/usr/bin/cosmic-panel")

    def test_installed_panel_applet(self):
        self.assertTrue(helper.is_applet(self.proc, self.target, self.uid))

    def test_other_user_or_binary(self):
        self.assertFalse(helper.is_applet(self.proc, self.target, self.uid + 1))
        self.assertFalse(helper.is_applet(self.proc, "/other/path", self.uid))

    def test_cli_probe_not_signalled(self):
        (self.proc / "cmdline").write_bytes(b"cosmic-ext-nebula-applet\0--probe\0")
        self.assertFalse(helper.is_applet(self.proc, self.target, self.uid))

    def test_non_panel_parent(self):
        (self.parent / "exe").unlink()
        (self.parent / "exe").symlink_to("/usr/bin/bash")
        self.assertFalse(helper.is_applet(self.proc, self.target, self.uid))

    def test_staged_uninstall_is_confined_to_destdir(self):
        repo = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as stage:
            root = Path(stage)
            targets = [
                root / "usr/local/bin/cosmic-ext-nebula-applet",
                root / "usr/share/applications/com.gpkvt.CosmicNebulaApplet.desktop",
                root / "usr/share/icons/hicolor/scalable/apps/com.gpkvt.CosmicNebulaApplet.svg",
            ]
            for target in targets:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.touch()
            args = ["make", "uninstall", f"DESTDIR={stage}", "PREFIX=/usr/local",
                    "BINDIR=/usr/local/bin", "DATADIR=/usr/share", "SUDO=false"]
            # Verify the recipe before running anything; never remove live files.
            dry_run = subprocess.check_output([*args, "-n"], cwd=repo, text=True)
            self.assertEqual(dry_run.strip(), "rm -f " + " ".join(f'"{p}"' for p in targets))
            subprocess.run(args, cwd=repo, check=True, capture_output=True)
            self.assertTrue(all(not p.exists() for p in targets))

    def test_root_skips_restart(self):
        with patch.object(helper.os, "getuid", return_value=0), patch.object(helper.os, "pidfd_open") as open_fd:
            self.assertEqual(helper.restart("/missing", self.root), 0)
            open_fd.assert_not_called()


if __name__ == "__main__":
    unittest.main()
