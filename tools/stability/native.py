"""Run reviewed MacDock libtest cases in separate, never-activated Windows desktops.

Only use a trusted, locally compiled test binary. A private desktop isolates
windows and a temporary profile isolates files. Neither is a security sandbox.
"""
from __future__ import annotations

import argparse
import mmap
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "overdrive"))
import isolate

# Select by exact function name, then require a unique, complete test path in
# the running binary. Moving a module is safe, deleting or duplicating a case
# is a failure. Do not accept arbitrary ignored tests via CLI.
GROUPS = {
    "input": (
        "ime_native_anchor_live",
        "notes_live",
        "bar_reopen_live",
        "tray_right_release_live",
        "auto_bar_live",
    ),
    # The application-list fixture explicitly controls a test pointer.
    "app-menu": ("apps_context_live",),
    "shutdown": ("panel_shutdown_commits_once_live",),
    "display": ("preview_dwell_resets_on_display_change_live",),
    "alerts": ("chat_alert_stream_live", "shared_notification_cursor_survives_monitor_removal", "hidden_chat_identity_live"),
    "geometry": ("timer_live",),
    "dock": (
        "fullscreen_geometry_live",
        "fullscreen_edge_live",
        "stalled_retraction_live",
        "live_glass_retracts_and_rearms_on_all_edges",
        "maximize_autohide_live",
        "autohide_controls_live",
        "drag_regions_live",
        "stale_click_targets_live",
        "quick_window_cycle",
    ),
    "animation": (
        "native_cycles_live",
        "mixed_placement",
        "stale_restore_live",
        "external_restore_handoff_live",
        "queued_restore_keeps_snapshot",
        "overlapping_minimize_live",
        "restore_pair_live",
        "sync_batch_live",
    ),
    "widget-input": ("widget_capture_handoff_live", "desktop_layer_recovery_live"),
    "widget-safety": (
        "widget_context_menu_and_drag_reject_external_layout_changes",
        "widget_editor_rejects_external_layout_replacement",
        "hidden_widget_primary_handoff_live",
        "stack_drag_after_rotation_live",
    ),
    "tray-accounting": ("native_tray_pixels_live",),
    "settings-layout": ("stage_preview_switch_fits_with_the_widget_editor",),
    "overview": ("preview_hosts_live", "picker_repeated_hosts_live"),
    "stage-input": ("capture_ownership_live",),
    "stage-handoff": (
        "visible_target_handoff_live",
        "external_foreground_redirect_live",
        "maximize_while_incoming_live",
        "peek_reentered_from_dock_live",
        "join_during_switch_live",
        "close_during_handoff_live",
        "redirect_during_async_restore_live",
        "wallpaper_during_priming_live",
    ),
    "stage": (
        "stage_live",
        "native_entry",
        "native_dpi",
        "native_edge_resize",
        "native_reduce_motion",
        "native_arc",
        "native_switch",
        "native_fold",
        "native_fold_reorder",
        "native_row_clock",
        "native_closing_reorder",
        "native_pixels",
        "native_reveal",
        "native_flow",
        "native_zoom",
        "native_badge_targets",
    ),
    "storage": (
        "config_recovery_and_interleaved_saves",
        "dock_edge_disk_cycle",
        "settings_disk_matrix",
        "rendered_controls_dispatch",
    ),
    "rendering": (
        "dib_lifetime_live",
        "staging_readback_live",
        "capture_device_cross_thread_live",
    ),
}


def registered(exe: Path, groups: list[str]) -> list[str]:
    if str(exe).startswith("\\\\") or exe.suffix.lower() != ".exe" or not exe.is_file():
        raise ValueError("Expected a local Rust test executable")
    # Never start the regular GUI executable, which ignores libtest flags.
    with exe.open("rb") as file:
        if file.read(2) != b"MZ":
            raise ValueError("Expected a Windows executable")
        with mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as image:
            if any(image.find(marker) < 0 for marker in (b"test-threads", b"ime_native_anchor_live")):
                raise ValueError("Expected the MacDock libtest executable")
            # Historical variants moved the physical pointer. Only run the new
            # per-Dock fixture, identified by its focus assertion.
            if "app-menu" in groups and image.find(b"keyboard focus must return to the list") < 0:
                raise ValueError("The application menu test requires the isolated pointer fixture")
    result = subprocess.run(
        [str(exe), "--list", "--ignored"], check=True, stdout=subprocess.PIPE, timeout=30
    )
    return [line[:-6] for line in result.stdout.decode().splitlines() if line.endswith(": test")]


def select(names: list[str], groups: list[str]) -> list[str]:
    cases = []
    for group in dict.fromkeys(groups):
        for leaf in GROUPS[group]:
            matches = [name for name in names if name.rsplit("::", 1)[-1] == leaf]
            if len(matches) != 1:
                raise ValueError(f"{leaf} should match exactly one test, found {matches}")
            cases.append(matches[0])
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("groups", choices=tuple(GROUPS), nargs="+")
    parser.add_argument("--list", action="store_true", help="Resolve tests, do not start a desktop")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("Requires Windows")
    exe = args.exe.resolve()
    cases = select(registered(exe, args.groups), args.groups)
    if args.list:
        print("\n".join(cases))
        return 0
    failed = []
    for case in cases:
        print(f"--- {case} ---", flush=True)
        try:
            code = isolate.run(exe, case, argparse.Namespace(host_memory=False))
        except (OSError, RuntimeError) as error:
            print(f"{case} failed: {error}", file=sys.stderr, flush=True)
            code = 1
        if code:
            failed.append((case, code))
    print(f"desktop suite: {len(cases) - len(failed)} passed, {len(failed)} failed")
    for case, code in failed:
        print(f"FAILED {case} ({code})")
    return int(bool(failed))


if __name__ == "__main__":
    raise SystemExit(main())
