"""MacDock 低开销分段压力与资源采样工具（Windows 10/11 x64，只读）。

用法示例：
  python -B tools/stability/soak_probe.py sample ^
    --pid 12345 --exe D:/MacDock-Preview-V2/YearEnd/target-wt-a/release/macdock.exe ^
    --phase A --count 60 --interval 2 --out YearEnd/logs/soak-a.jsonl

  python -B tools/stability/soak_probe.py report ^
    --input YearEnd/logs/soak-all.jsonl --output YearEnd/logs/soak-report.md ^
    --version v3-dev --commit d011f7d --condition "无并行编译窗口"
"""

from __future__ import annotations

import argparse
import collections
import ctypes as c
import ctypes.wintypes as w
import json
import math
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

# 标准测试阶段定义（支持 A..H 及自定义阶段名）
PHASES = {
    "A": "静置",
    "B": "切窗",
    "C": "预览",
    "D": "最小化恢复",
    "E": "台前调度",
    "F": "窗口创建销毁",
    "G": "组合压力",
    "H": "停止回落",
}

DEFAULT_DAILY_DIR = Path(r"D:\MacDock-Preview-V2")
DEFAULT_DAILY_EXE = DEFAULT_DAILY_DIR / "macdock.exe"

# Windows API 常量
PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010
STILL_ACTIVE = 259
PROCESS_HANDLE_INFORMATION = 51
STATUS_INFO_LENGTH_MISMATCH = 0xC0000004
STATUS_BUFFER_TOO_SMALL = 0xC0000023
TH32CS_SNAPTHREAD = 0x00000004
INVALID_HANDLE_VALUE = ctypes_invalid = w.HANDLE(-1).value
GR_GDIOBJECTS = 0
GR_USEROBJECTS = 1


def normalize_path(path: str | Path) -> str:
    """规范化 Windows 路径用于大小写不敏感比较。"""
    return str(Path(path).resolve()).replace("/", "\\").lower()


def validate_target_exe(
    actual_exe: str | Path,
    expected_exe: str | Path,
    *,
    forbidden_paths: list[str | Path] | None = None,
    allow_daily: bool = False,
    allow_libtest: bool = False,
) -> None:
    """校验采样目标进程 EXE 与预期一致，且默认拒绝触碰日用程序路径。"""
    actual_norm = normalize_path(actual_exe)
    expected_norm = normalize_path(expected_exe)
    if actual_norm != expected_norm:
        raise ValueError(f"进程路径不匹配: actual={actual_exe} expected={expected_exe}")

    blocked = [DEFAULT_DAILY_EXE]
    if forbidden_paths:
        blocked.extend(forbidden_paths)
    if not allow_daily:
        for bad in blocked:
            if actual_norm == normalize_path(bad):
                raise ValueError(f"拒绝采样日用/受保护程序路径: {actual_exe}")
    elif allow_libtest and actual_norm == normalize_path(DEFAULT_DAILY_EXE):
        # 启用 --allow-libtest 时仍永久硬拒绝日用程序路径。
        raise ValueError(f"永久拒绝在 libtest 模式下采样日用程序路径: {actual_exe}")

    name_lower = Path(actual_exe).name.lower()
    is_macdock = name_lower == "macdock.exe"
    is_libtest = allow_libtest and name_lower.startswith("macdock-") and name_lower.endswith(".exe")
    if not (is_macdock or is_libtest):
        raise ValueError(f"目标进程不是 macdock.exe{' 或 macdock-*.exe' if allow_libtest else ''}: {actual_exe}")


class _ProcessMemoryCountersEx(c.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("PageFaultCount", w.DWORD),
        ("PeakWorkingSetSize", c.c_size_t),
        ("WorkingSetSize", c.c_size_t),
        ("QuotaPeakPagedPoolUsage", c.c_size_t),
        ("QuotaPagedPoolUsage", c.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", c.c_size_t),
        ("QuotaNonPagedPoolUsage", c.c_size_t),
        ("PagefileUsage", c.c_size_t),
        ("PeakPagefileUsage", c.c_size_t),
        ("PrivateUsage", c.c_size_t),
    ]


class _ThreadEntry32(c.Structure):
    _fields_ = [
        ("dwSize", w.DWORD),
        ("cntUsage", w.DWORD),
        ("th32ThreadID", w.DWORD),
        ("th32OwnerProcessID", w.DWORD),
        ("tpBasePri", w.LONG),
        ("tpDeltaPri", w.LONG),
        ("dwFlags", w.DWORD),
    ]


def _top_object_types(counts: dict[str, int], top_n: int = 8) -> dict[str, int]:
    """保留数量最多的 Top N 内核对象类型编号计数。"""
    items = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
    return dict(items[:top_n])


def _decode_process_output(raw: bytes | str | None) -> str:
    """安全解码外部命令输出（兼容中文 Windows GBK/MBCS 字节，避免 UTF-8 模式抛异常）。"""
    if raw is None:
        return ""
    if isinstance(raw, str):
        return raw
    if sys.platform == "win32":
        return raw.decode("mbcs", errors="replace")
    return raw.decode("utf-8", errors="replace")


def _parse_typeperf_gpu_output(output: str) -> float | None:
    """解析 typeperf 单进程 GPU Engine 利用率文本输出。"""
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    # 最后一段数据行包含时间戳及各 GPU 引擎列
    data_lines = [ln for ln in lines if ln.startswith('"') and "," in ln]
    if len(data_lines) < 2:
        return None
    raw_values = [cell.strip().strip('"') for cell in data_lines[-1].split(",")[1:]]
    total = 0.0
    parsed = 0
    for val in raw_values:
        if not val:
            continue
        try:
            num = float(val)
        except ValueError:
            continue
        if math.isfinite(num) and num >= 0.0:
            total += num
            parsed += 1
    return round(total, 3) if parsed > 0 else None


def _read_gpu_util_pct(pid: int) -> float | None:
    """尝试通过 typeperf 读取单进程 GPU 引擎利用率；不可用时返回 None（绝不编造）。"""
    counter = rf"\GPU Engine(pid_{pid}_*)\Utilization Percentage"
    try:
        proc = subprocess.run(
            ["typeperf", "-sc", "1", counter],
            capture_output=True,
            text=False,
            timeout=2.5,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0:
        return None
    return _parse_typeperf_gpu_output(_decode_process_output(proc.stdout))


class WindowsProcessProbe:
    """只读采集单个本地 Windows x64 MacDock 进程的资源快照。"""

    def __init__(
        self,
        pid: int,
        expected_exe: str | Path,
        *,
        allow_daily: bool = False,
        allow_libtest: bool = False,
        forbidden_paths: list[str | Path] | None = None,
        enable_gpu: bool = False,
        top_types: int = 8,
    ) -> None:
        if c.sizeof(c.c_void_p) != 8:
            raise RuntimeError("仅支持 Windows x64")
        self.pid = pid
        self.enable_gpu = enable_gpu
        self.top_types = top_types
        self._gpu_available = enable_gpu
        self._last_cpu: float | None = None
        self._last_t: float | None = None

        self.k = c.WinDLL("kernel32", use_last_error=True)
        self.nt = c.WinDLL("ntdll")
        self.user = c.WinDLL("user32")
        self.psapi = c.WinDLL("psapi")

        self.k.OpenProcess.restype = w.HANDLE
        self.k.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
        self.k.CreateToolhelp32Snapshot.restype = w.HANDLE
        self.k.CreateToolhelp32Snapshot.argtypes = [w.DWORD, w.DWORD]
        self.k.Thread32First.restype = w.BOOL
        self.k.Thread32First.argtypes = [w.HANDLE, c.POINTER(_ThreadEntry32)]
        self.k.Thread32Next.restype = w.BOOL
        self.k.Thread32Next.argtypes = [w.HANDLE, c.POINTER(_ThreadEntry32)]
        self.k.CloseHandle.argtypes = [w.HANDLE]

        h = w.HANDLE(self.k.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid))
        if not h:
            raise c.WinError(c.get_last_error())
        self.handle = h
        try:
            buf = c.create_unicode_buffer(4096)
            size = w.DWORD(len(buf))
            if not self.k.QueryFullProcessImageNameW(h, 0, buf, c.byref(size)):
                raise c.WinError(c.get_last_error())
            self.actual_exe = buf.value
            validate_target_exe(
                self.actual_exe,
                expected_exe,
                forbidden_paths=forbidden_paths,
                allow_daily=allow_daily,
                allow_libtest=allow_libtest,
            )
        except Exception:
            self.close()
            raise

    def close(self) -> None:
        if getattr(self, "handle", None):
            self.k.CloseHandle(self.handle)
            self.handle = None

    def _query_handle_types(self) -> dict[str, int]:
        size = 65536
        for _ in range(8):
            data = c.create_string_buffer(size)
            used = w.ULONG()
            status = self.nt.NtQueryInformationProcess(
                self.handle, PROCESS_HANDLE_INFORMATION, data, size, c.byref(used)
            )
            if status == 0:
                count = c.c_size_t.from_buffer(data).value
                if count > (size - 16) // 40:
                    return {"error_layout": 1}
                counter = collections.Counter(
                    str(c.c_uint32.from_buffer(data, 16 + 40 * i + 28).value)
                    for i in range(count)
                )
                return _top_object_types(dict(counter), self.top_types)
            if (status & 0xFFFFFFFF) not in (STATUS_INFO_LENGTH_MISMATCH, STATUS_BUFFER_TOO_SMALL):
                return {"error": int(status & 0xFFFFFFFF)}
            size = max(used.value, size * 2)
        return {"error_overflow": 1}

    def _query_thread_count(self) -> int | None:
        snap = self.k.CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
        if not snap or snap == INVALID_HANDLE_VALUE:
            return None
        try:
            entry = _ThreadEntry32()
            entry.dwSize = c.sizeof(_ThreadEntry32)
            count = 0
            if self.k.Thread32First(snap, c.byref(entry)):
                while True:
                    if entry.th32OwnerProcessID == self.pid:
                        count += 1
                    if not self.k.Thread32Next(snap, c.byref(entry)):
                        break
            return count
        finally:
            self.k.CloseHandle(snap)

    def read(self, phase: str) -> dict[str, Any] | None:
        code = w.DWORD()
        if not self.k.GetExitCodeProcess(self.handle, c.byref(code)) or code.value != STILL_ACTIVE:
            return None
        now = time.time()
        handles = w.DWORD()
        if not self.k.GetProcessHandleCount(self.handle, c.byref(handles)):
            raise c.WinError(c.get_last_error())
        times = [c.c_uint64() for _ in range(4)]
        if not self.k.GetProcessTimes(self.handle, *[c.byref(v) for v in times]):
            raise c.WinError(c.get_last_error())
        cpu_total = (times[2].value + times[3].value) * 1e-7
        cpu_delta = None
        cpu_pct_one_core = None
        if self._last_cpu is not None and self._last_t is not None and now > self._last_t:
            cpu_delta = max(0.0, cpu_total - self._last_cpu)
            cpu_pct_one_core = round(cpu_delta / (now - self._last_t) * 100.0, 2)
        self._last_cpu = cpu_total
        self._last_t = now

        mm = _ProcessMemoryCountersEx()
        mm.cb = c.sizeof(mm)
        if not self.psapi.GetProcessMemoryInfo(self.handle, c.byref(mm), mm.cb):
            raise c.WinError(c.get_last_error())

        gpu_pct = None
        if self._gpu_available:
            gpu_pct = _read_gpu_util_pct(self.pid)
            if gpu_pct is None:
                # 首次不可用即停用，避免反复 fork 子进程增加采样开销。
                self._gpu_available = False

        return {
            "t": now,
            "pid": self.pid,
            "phase": phase,
            "exe": self.actual_exe,
            "handles": int(handles.value),
            "gdi": int(self.user.GetGuiResources(self.handle, GR_GDIOBJECTS)),
            "user": int(self.user.GetGuiResources(self.handle, GR_USEROBJECTS)),
            "threads": self._query_thread_count(),
            "private": int(mm.PrivateUsage),
            "rss": int(mm.WorkingSetSize),
            "cpu": round(cpu_total, 6),
            "cpu_delta": round(cpu_delta, 6) if cpu_delta is not None else None,
            "cpu_pct_one_core": cpu_pct_one_core,
            "gpu_util_pct": gpu_pct,
            "types": self._query_handle_types(),
        }


def _linear_slope(points: list[tuple[float, float]]) -> float:
    """最小二乘斜率（单位/秒）。点数不足 2 返回 0。"""
    n = len(points)
    if n < 2:
        return 0.0
    t0 = points[0][0]
    xs = [t - t0 for t, _ in points]
    ys = [y for _, y in points]
    mx = sum(xs) / n
    my = sum(ys) / n
    denom = sum((x - mx) ** 2 for x in xs)
    if denom <= 0.0:
        return 0.0
    return sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / denom


def is_monotonic_rising(
    samples: list[dict[str, Any]],
    field: str,
    *,
    min_delta: float,
    min_ratio_non_decreasing: float = 0.75,
) -> bool:
    """判定指标是否在序列中呈持续单调上升趋势。

    同时要求：
    1. 有效样本 >= 4；
    2. 尾值 - 首值 >= min_delta；
    3. 线性斜率 > 0；
    4. 相邻增量非负比例 >= min_ratio_non_decreasing。
    """
    pts = [(float(r["t"]), float(r[field])) for r in samples if r.get(field) is not None]
    if len(pts) < 4:
        return False
    delta = pts[-1][1] - pts[0][1]
    if delta < min_delta:
        return False
    if _linear_slope(pts) <= 0.0:
        return False
    non_dec = sum(1 for i in range(1, len(pts)) if pts[i][1] >= pts[i - 1][1])
    return (non_dec / (len(pts) - 1)) >= min_ratio_non_decreasing


def trend_label(rows, field, threshold):
    valid = [r for r in rows if r.get(field) is not None]
    if len(valid) < 4:
        return "样本不足"
    if not is_monotonic_rising(valid, field, min_delta=threshold):
        return "否"
    # 不把前几次首次分配后持平的序列报成持续增长，也保留阶跃供复核。
    late = valid[len(valid) // 2:]
    if len(late) >= 4 and max(r[field] for r in late) - min(r[field] for r in late) < threshold / 4:
        return "前段增长，后半段趋稳（复核阶跃）"
    return "是"


def compute_plateau(
    samples: list[dict[str, Any]],
    field: str,
    *,
    settle_seconds: float = 120.0,
) -> float | None:
    """计算停止压力后满 settle_seconds 秒的平台值（后半段均值）；不足则返回 None。"""
    pts = [(float(r["t"]), float(r[field])) for r in samples if r.get(field) is not None]
    if not pts:
        return None
    start_t = pts[0][0]
    tail = [v for t, v in pts if (t - start_t) >= settle_seconds]
    if not tail:
        return None
    return sum(tail) / len(tail)


def summarize_phase(rows: list[dict[str, Any]], field: str) -> dict[str, float | None]:
    """统计单一阶段某个指标的 start/peak/end/delta。"""
    vals = [float(r[field]) for r in rows if r.get(field) is not None]
    if not vals:
        return {"start": None, "peak": None, "end": None, "delta": None}
    return {
        "start": vals[0],
        "peak": max(vals),
        "end": vals[-1],
        "delta": vals[-1] - vals[0],
    }


def load_jsonl(path: str | Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    with open(path, "r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            rows.append(json.loads(line))
    return rows


def group_phases(rows: list[dict[str, Any]]) -> list[tuple[str, list[dict[str, Any]]]]:
    """按出现顺序分组连续或同名阶段（合并同名阶段保留时间顺序）。"""
    ordered: dict[str, list[dict[str, Any]]] = {}
    for row in sorted(rows, key=lambda r: float(r.get("t", 0.0))):
        phase = str(row.get("phase") or "A")
        ordered.setdefault(phase, []).append(row)
    return list(ordered.items())


def _fmt_num(val: float | None, *, scale: float = 1.0, digits: int = 1, unit: str = "") -> str:
    if val is None:
        return "null"
    return f"{val * scale:.{digits}f}{unit}"


def build_markdown_report(
    rows: list[dict[str, Any]],
    *,
    version: str = "未标注",
    commit: str = "未标注",
    condition: str = "未标注",
    settle_seconds: float = 120.0,
) -> str:
    """从 JSONL 采样记录生成分段对照 Markdown 报告。"""
    if not rows:
        return "# MacDock 稳定性压力采样报告\n\n> 无有效采样记录。\n"

    rows_sorted = sorted(rows, key=lambda r: float(r.get("t", 0.0)))
    phases = group_phases(rows_sorted)
    duration_s = float(rows_sorted[-1]["t"]) - float(rows_sorted[0]["t"])
    has_gpu = any(r.get("gpu_util_pct") is not None for r in rows_sorted)
    exe_sample = next((r.get("exe") for r in rows_sorted if r.get("exe")), "未记录")

    lines = [
        "# MacDock 稳定性压力采样报告",
        "",
        "## 元信息与采样口径",
        "",
        f"- 版本：{version}",
        f"- 提交：{commit}",
        f"- 运行条件：{condition}",
        f"- 目标程序：{exe_sample}",
        f"- 总样本数：{len(rows_sorted)}",
        f"- 总覆盖时长：{duration_s:.1f} s",
        f"- 回落平台阈值：{settle_seconds:.0f} s（取 H 阶段起始 +{settle_seconds:.0f} s 之后的均值）",
        f"- GPU 计数器：{'可用（typeperf 单进程 GPU Engine）' if has_gpu else '不可用（显式记录为 null，未编造）'}",
        "- 指标口径：`handles`=进程句柄总数；`gdi`/`user`=GUI 资源对象数；`threads`=Toolhelp 线程数；`private`=Private Bytes；`rss`=Working Set；`types`=NtQueryInformationProcess(51) 返回的 ObjectTypeIndex Top 计数。",
        "",
        "## 分段对照汇总",
        "",
        "| 阶段 | 说明 | 样本 | 句柄 (起/峰/止) | GDI (起/峰/止) | USER (起/峰/止) | 线程 (起/峰/止) | Private MB (起/峰/止) | RSS MB (起/峰/止) | GPU % (峰) | 句柄单调上升 | 内存单调上升 |",
        "| --- | --- | ---: | --- | --- | --- | --- | --- | --- | ---: | :---: | :---: |",
    ]

    mb = 1.0 / (1024.0 * 1024.0)
    for phase, p_rows in phases:
        desc = PHASES.get(phase, "自定义")
        h = summarize_phase(p_rows, "handles")
        g = summarize_phase(p_rows, "gdi")
        u = summarize_phase(p_rows, "user")
        th = summarize_phase(p_rows, "threads")
        prv = summarize_phase(p_rows, "private")
        rss = summarize_phase(p_rows, "rss")
        gpu = summarize_phase(p_rows, "gpu_util_pct")
        h_rise = trend_label(p_rows, "handles", 20)
        m_rise = trend_label(p_rows, "private", 16 * 1024 * 1024)
        lines.append(
            f"| {phase} | {desc} | {len(p_rows)} | "
            f"{_fmt_num(h['start'], digits=0)}/{_fmt_num(h['peak'], digits=0)}/{_fmt_num(h['end'], digits=0)} | "
            f"{_fmt_num(g['start'], digits=0)}/{_fmt_num(g['peak'], digits=0)}/{_fmt_num(g['end'], digits=0)} | "
            f"{_fmt_num(u['start'], digits=0)}/{_fmt_num(u['peak'], digits=0)}/{_fmt_num(u['end'], digits=0)} | "
            f"{_fmt_num(th['start'], digits=0)}/{_fmt_num(th['peak'], digits=0)}/{_fmt_num(th['end'], digits=0)} | "
            f"{_fmt_num(prv['start'], scale=mb)}/{_fmt_num(prv['peak'], scale=mb)}/{_fmt_num(prv['end'], scale=mb)} | "
            f"{_fmt_num(rss['start'], scale=mb)}/{_fmt_num(rss['peak'], scale=mb)}/{_fmt_num(rss['end'], scale=mb)} | "
            f"{_fmt_num(gpu['peak'], digits=2)} | {h_rise} | {m_rise} |"
        )

    # H 阶段回落平台值
    lines.extend(["", "## 停止压力回落平台值（H 阶段）", ""])
    h_rows = dict(phases).get("H", [])
    if not h_rows:
        lines.append("- 未采集到 H 阶段数据，无法计算回落平台值。")
    else:
        ph_handles = compute_plateau(h_rows, "handles", settle_seconds=settle_seconds)
        ph_private = compute_plateau(h_rows, "private", settle_seconds=settle_seconds)
        ph_rss = compute_plateau(h_rows, "rss", settle_seconds=settle_seconds)
        ph_gdi = compute_plateau(h_rows, "gdi", settle_seconds=settle_seconds)
        ph_user = compute_plateau(h_rows, "user", settle_seconds=settle_seconds)
        ph_threads = compute_plateau(h_rows, "threads", settle_seconds=settle_seconds)
        h_span = float(h_rows[-1]["t"]) - float(h_rows[0]["t"])
        if ph_handles is None:
            lines.append(
                f"- H 阶段覆盖时长仅 {h_span:.1f} s，不足 {settle_seconds:.0f} s，平台值暂记为数据不足。"
            )
        else:
            lines.extend([
                f"- H 阶段覆盖时长：{h_span:.1f} s",
                f"- 句柄平台值：{ph_handles:.1f}",
                f"- Private Bytes 平台值：{ph_private * mb:.2f} MB" if ph_private is not None else "- Private Bytes 平台值：null",
                f"- Working Set 平台值：{ph_rss * mb:.2f} MB" if ph_rss is not None else "- Working Set 平台值：null",
                f"- GDI 对象平台值：{ph_gdi:.1f}" if ph_gdi is not None else "- GDI 对象平台值：null",
                f"- USER 对象平台值：{ph_user:.1f}" if ph_user is not None else "- USER 对象平台值：null",
                f"- 线程数平台值：{ph_threads:.1f}" if ph_threads is not None else "- 线程数平台值：null",
            ])

    # 内核对象类型 Top 变化
    first_types = {k: int(v) for k, v in (rows_sorted[0].get("types") or {}).items() if isinstance(v, (int, float)) and not k.startswith("error")}
    last_types = {k: int(v) for k, v in (rows_sorted[-1].get("types") or {}).items() if isinstance(v, (int, float)) and not k.startswith("error")}
    all_keys = sorted(set(first_types) | set(last_types), key=lambda k: -(last_types.get(k, 0) - first_types.get(k, 0)))
    lines.extend(["", "## 内核对象类型（ObjectTypeIndex）首尾变化", ""])
    if not all_keys:
        lines.append("- 无可用的 ObjectTypeIndex 明细。")
    else:
        lines.append("| ObjectTypeIndex | 起始 | 结束 | 增量 |")
        lines.append("| --- | ---: | ---: | ---: |")
        for key in all_keys[:10]:
            s_val = first_types.get(key, 0)
            e_val = last_types.get(key, 0)
            lines.append(f"| {key} | {s_val} | {e_val} | {e_val - s_val:+d} |")

    # 静置和首次建窗的阶跃不能直接与后续阶段拼接为持续泄漏。
    # 保留原始首尾差异和每段的独立判断，避免漏报初始化阶段本身的增长。
    warm = dict(phases)
    steady = rows_sorted
    if "A" in warm and "B" in warm:
        start = warm["B"][0]["t"]
        steady = [r for r in rows_sorted if r["t"] >= start and r["phase"] != "A"]
        lines.append(f"\n冷启动 A 单列，B 起首尾句柄 {steady[0]['handles']} → {steady[-1]['handles']}。")
    global_h_rise = trend_label(steady, "handles", 50)
    global_m_rise = trend_label(steady, "private", 32 * 1024 * 1024)
    if len(steady) < 4:
        return "\n".join(lines + ["", "## 总体趋势判定", "样本不足，无法判定。", ""])
    lines.extend([
        "",
        "## 总体趋势判定",
        "只作趋势筛查，少于 4 点的阶段无法判定，短测不能排除长期泄漏。",
        "",
        f"- 句柄总数持续单调上升：{'是（疑似泄漏，需复核 Top ObjectTypeIndex）' if global_h_rise == '是' else global_h_rise}",
        f"- Private Bytes 持续单调上升：{'是（疑似内存增长，需复核阶段增量）' if global_m_rise == '是' else global_m_rise}",
        "",
    ])
    return "\n".join(lines)


def _cmd_sample(args: argparse.Namespace) -> int:
    probe = WindowsProcessProbe(
        args.pid,
        args.exe,
        allow_daily=args.allow_daily,
        allow_libtest=args.allow_libtest,
        forbidden_paths=args.forbid,
        enable_gpu=args.enable_gpu,
        top_types=args.top_types,
    )
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    mode = "a" if args.append else "w"
    try:
        with open(out_path, mode, encoding="utf-8") as fh:
            for i in range(args.count):
                row = probe.read(args.phase)
                if row is None:
                    break
                fh.write(json.dumps(row, ensure_ascii=False) + "\n")
                fh.flush()
                if i == 0:
                    print(json.dumps(row, ensure_ascii=False), flush=True)
                if i + 1 < args.count:
                    time.sleep(args.interval)
    finally:
        probe.close()
    return 0


def _cmd_report(args: argparse.Namespace) -> int:
    rows = load_jsonl(args.input)
    md = build_markdown_report(
        rows,
        version=args.version,
        commit=args.commit,
        condition=args.condition,
        settle_seconds=args.settle_seconds,
    )
    if args.output:
        out_path = Path(args.output)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(md, encoding="utf-8")
    else:
        print(md)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="MacDock 只读资源采样与分段报告工具")
    sub = parser.add_subparsers(dest="command", required=True)

    sp = sub.add_parser("sample", help="按阶段采样单个目标 MacDock 测试进程")
    sp.add_argument("--pid", type=int, required=True)
    sp.add_argument("--exe", required=True, help="预期测试进程完整路径")
    sp.add_argument("--phase", default="A", help="阶段标签（A..H 或自定义）")
    sp.add_argument("--count", type=int, default=30)
    sp.add_argument("--interval", type=float, default=2.0)
    sp.add_argument("--out", required=True, help="输出 JSONL 路径")
    sp.add_argument("--append", action="store_true", help="追加到已有 JSONL 文件")
    sp.add_argument("--top-types", type=int, default=8)
    sp.add_argument("--enable-gpu", action="store_true", help="尝试读取单进程 GPU 计数器（失败自动置 null）")
    sp.add_argument("--forbid", action="append", default=[], help="额外禁止采样的 EXE 路径")
    sp.add_argument("--allow-daily", action="store_true", help="显式允许采样默认日用路径（默认禁止）")
    sp.add_argument("--allow-libtest", action="store_true", help="允许采样本地 macdock-*.exe 测试二进制（仍永久拒绝日用 macdock.exe）")
    sp.set_defaults(func=_cmd_sample)

    rp = sub.add_parser("report", help="从 JSONL 汇总生成 Markdown 分段对照报告")
    rp.add_argument("--input", required=True)
    rp.add_argument("--output")
    rp.add_argument("--version", default="未标注")
    rp.add_argument("--commit", default="未标注")
    rp.add_argument("--condition", default="未标注")
    rp.add_argument("--settle-seconds", type=float, default=120.0)
    rp.set_defaults(func=_cmd_report)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
