"""只读当前提交，核对旧任务范围或预览 Yunine Command Center V2 调查表。"""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
MAP = "docs/module-paths.json"
PROJECT = "https://github.com/Yuniuy/MacDock"


def git(*args):
    # 不允许部分克隆按需联网。固定对象后不再读取工作树、暂存区或可变分支名。
    return subprocess.check_output(
        ["git", "--no-optional-locks", "--no-replace-objects", "-c", "protocol.allow=never", *args],
        cwd=ROOT,
        env={**os.environ, "GIT_NO_LAZY_FETCH": "1", "GIT_TERMINAL_PROMPT": "0"},
    )


class Head:
    def __init__(self):
        self.sha = git("rev-parse", "--verify", "HEAD^{commit}").decode("ascii").strip()
        self.files = {}
        for entry in git("ls-tree", "-rz", self.sha).split(b"\0"):
            if entry:
                meta, path = entry.split(b"\t", 1)
                mode, kind, oid = meta.split()
                if mode in (b"100644", b"100755") and kind == b"blob":
                    self.files[path.decode("utf-8")] = oid.decode("ascii")

    def read(self, path):
        if path not in self.files:
            raise ValueError(f"提交中缺少普通文件 {path}")
        return git("cat-file", "blob", self.files[path]).decode("utf-8-sig")


def unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError(f"{MAP} 中有重复键")
    return result


def valid(path):
    return (isinstance(path, str) and path == path.strip()
            and not re.search(r"[\\:*?,，\[\]\x00-\x1f]", path)
            and not {"", ".", "..", ".git"}.intersection(path.split("/")))


def scope(head, old, current):
    mapping = json.loads(head.read(MAP), object_pairs_hook=unique)
    if not isinstance(mapping, dict) or not mapping:
        raise ValueError(f"{MAP} 应为非空对象")
    for name, paths in mapping.items():
        if (not valid(name) or not isinstance(paths, list) or not paths
                or not all(valid(p) and p in head.files for p in paths)
                or len(paths) != len(set(paths))):
            raise ValueError(f"{MAP} 存在无效映射或目标缺失 {name}")
    for path in old:
        if not valid(path) or (path not in head.files and path not in mapping):
            raise ValueError(f"未找到原路径 {path}")
    for path in current:
        if not valid(path) or path not in head.files:
            raise ValueError(f"当前范围须填写现存文件，历史路径请用 --old {path}")
    if len(current) > 20 or len(set(current)) != len(current):
        raise ValueError("V2 单次源码核对至多接受 20 个不重复路径")
    # 旧文件可能仍在，且部分职责已经迁出。候选只提示人工复核，不能代替审批。
    candidates = {name: mapping.get(name, [name]) for name in old}
    expanded = {p for paths in candidates.values() for p in paths}
    rules = sorted(p for p in head.files if p.split("/")[-1].casefold() == "agents.md")

    def applicable(paths):
        return [p for p in rules if "/" not in p or any(
            path.startswith(p.rsplit("/", 1)[0] + "/") for path in paths)]

    return {
        "head": head.sha,
        "mapped_origins": len(mapping),
        "mapped_files": len({p for paths in mapping.values() for p in paths}),
        "old_candidates": candidates,
        "candidate_rules": applicable(expanded) if expanded else [],
        "current": current,
        "current_rules": applicable(current) if current else [],
        "possible_overlap": sorted(expanded.intersection(current)),
        "all_rules": rules,
    }


def table(text, document, header, width):
    lines = text.splitlines()
    start = next((i for i, line in enumerate(lines)
                  if line.startswith("|") and line[1:].lstrip().startswith(header)), None)
    if start is None or start + 2 >= len(lines) or not lines[start + 1].startswith("|---"):
        raise ValueError(f"{document} 缺少调查表")
    for index in range(start + 2, len(lines)):
        line = lines[index].strip()
        if not line:
            break
        cells = [v.strip() for v in line[1:-1].split("|")]
        if not line.startswith("|") or not line.endswith("|") or len(cells) != width or not all(cells):
            raise ValueError(f"{document} 第 {index+1} 行需核对列数与内容")
        yield index + 1, cells


def references(text):
    # V2 会把正文内的 URL 视作疑似本机路径。仅将可核实的本仓链接保留为编号和标题。
    pattern = r"\[(#([1-9]\d*)(?!\d)[^\]]*)\]\(" + re.escape(PROJECT) + r"/(?:issues|pull)/\2\)"
    plain = re.sub(pattern, r"\1", text)
    if "://" in plain:
        raise ValueError("表格内存在其他链接或编号不符，请独立核对来源")
    return plain


def report(head):
    # V2 只接收四列 Issue 与五列 PR。保留证据，不以格式转换替代验收和任务认领。
    result = [f"# MacDock 本地调查预览 · {head.sha}"]
    seen = set()
    for doc, header, kind, width in [
        ("docs/issues.md", "编号", "issues", 5),
        ("docs/pr-review.md", "PR、", "pull", 4),
    ]:
        columns = ["编号", "判断", "记录", "证据"]
        if kind == "pull":
            columns.insert(1, "作者和头提交")
        result.extend(["", "|" + "|".join(columns) + "|", "|---" * len(columns) + "|"])
        count = 0
        text = head.read(doc)
        for line, cells in table(text, doc, header, width):
            match = re.fullmatch(r"\[#([1-9]\d*)\]\(" + re.escape(PROJECT + "/" + kind)
                                 + r"/\1\)(.*)", cells[0])
            if not match or match[1] in seen:
                raise ValueError(f"{doc} 第 {line} 行编号重复或链接不匹配")
            num, author = match[1], references(match[2].strip())
            cells[1:] = [references(value) for value in cells[1:]]
            seen.add(num)
            source = f"{doc}#L{line} @ {head.sha[:12]}"
            if kind == "issues":
                _, priority, subject, cause, status = cells
                if author or not re.fullmatch("P[0-3]", priority):
                    raise ValueError(f"{doc} 第 {line} 行编号或级别不匹配")
                row = [f"[#{num} {subject}]({PROJECT}/issues/{num})",
                       f"{priority} · {status}", cause, source]
            else:
                _, links, decision, conflict = cells
                if not author:
                    raise ValueError(f"{doc} 第 {line} 行缺少作者和头提交")
                # V2 不保留 PR 第二列，所以证据内也要有原作者、头提交和基线冲突。
                row = [f"[#{num} {author}]({PROJECT}/pull/{num})", author, "静态审查",
                       f"{links} · {decision}", f"{author} · General 冲突 {conflict} · {source}"]
            result.append("|" + "|".join(row) + "|")
            count += 1
        if not count or count != len(re.findall(r"(?m)^\|\s*\[#", text)):
            raise ValueError(f"{doc} 缺少调查数据或表格被分段")
    return "\n".join(result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("current", nargs="*", help="已核对的当前具体路径")
    parser.add_argument("--old", action="append", default=[], help="旧任务或 PR 路径，可重复")
    parser.add_argument("--report", action="store_true", help="预览调查表，不提交或发送")
    args = parser.parse_args()
    if args.report and (args.old or args.current):
        parser.error("--report 单独使用")
    try:
        head = Head()
        print(report(head) if args.report else json.dumps(
            scope(head, args.old, args.current), ensure_ascii=False, indent=2))
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
