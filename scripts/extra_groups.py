#!/usr/bin/env python3
"""Raft 额外组配置（deploy_raft/extra_groups.yaml）读写辅助。

仅使用 Python 标准库，不依赖 PyYAML。支持的 YAML 结构（与生成结果一致）：

    groups:
      - id: node_registry
        name: node_registry
        members: [1, 2, 3, 4, 5]
        bootstrap: 2

命令行：
    extra_groups.py specs  <file>                  打印 "id:name:成员:自举" 分号串（给 bash 用）
    extra_groups.py add    <file> <spec>           追加/覆盖一个组（spec 同上格式）
    extra_groups.py remove <file> <group_id>       删除一个组
    extra_groups.py ids    <file>                  打印所有组 id（空格分隔）
"""

from __future__ import annotations

import sys
from pathlib import Path

HEADER = """# Raft 额外组（滑动窗口之外的组）配置，由 deploy_raft_cluster.sh 读写。
# 字段：id=组ID，name=组名称，members=成员节点号，bootstrap=自举节点号（须为成员之一）
"""


def _scalar(v: str) -> str:
    v = v.strip()
    if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
        return v[1:-1]
    return v


def _assign(g: dict, key: str, value: str) -> None:
    value = value.strip()
    if key == "members":
        if value.startswith("["):
            inner = value.strip("[]").strip()
            g["members"] = [int(_scalar(x)) for x in inner.split(",") if x.strip()]
        elif value:
            g["members"] = [int(_scalar(value))]
        else:
            g["members"] = []
    elif key == "bootstrap":
        g["bootstrap"] = int(_scalar(value)) if value else None
    elif key in ("id", "name"):
        g[key] = _scalar(value)


def load(path: str) -> list[dict]:
    """解析 groups 列表；文件不存在返回空列表。"""
    p = Path(path)
    if not p.exists():
        return []
    groups: list[dict] = []
    cur: dict | None = None
    in_members = False
    for raw in p.read_text(encoding="utf-8").splitlines():
        line = raw.rstrip()
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if stripped == "groups:" or stripped == "groups: []":
            continue
        if stripped.startswith("- ") and in_members and cur is not None:
            cur["members"].append(int(_scalar(stripped[2:])))
            continue
        if stripped == "-" or stripped.startswith("- "):
            cur = {"id": "", "name": "", "members": [], "bootstrap": None}
            groups.append(cur)
            in_members = False
            rest = stripped[1:].strip()
            if rest:
                k, _, v = rest.partition(":")
                if k.strip() == "members":
                    _assign(cur, "members", v)
                else:
                    _assign(cur, k.strip(), v.strip())
            continue
        if cur is None:
            continue
        k, _, v = stripped.partition(":")
        if k.strip() == "members":
            _assign(cur, "members", v)
            in_members = not v.strip()
        else:
            in_members = False
            _assign(cur, k.strip(), v)
    return [g for g in groups if g.get("id")]


def dump(path: str, groups: list[dict]) -> None:
    lines = [HEADER.rstrip("\n"), "groups:"]
    for g in groups:
        name = g.get("name") or g["id"]
        members = ", ".join(str(m) for m in g.get("members") or [])
        bs = g.get("bootstrap")
        lines.append(f"  - id: {g['id']}")
        lines.append(f"    name: {name}")
        lines.append(f"    members: [{members}]")
        if bs is not None:
            lines.append(f"    bootstrap: {bs}")
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("\n".join(lines) + "\n", encoding="utf-8")


def parse_spec(spec: str) -> dict:
    """解析 "id:name:成员1,成员2:自举节点" 串。"""
    parts = spec.strip().split(":")
    if len(parts) < 3:
        raise SystemExit(f"错误：额外组格式应为 id:name:成员:自举，实际：{spec}")
    ex_id, ex_name, members = parts[0], parts[1], parts[2]
    bootstrap = int(parts[3]) if len(parts) > 3 and parts[3] else int(members.split(",")[0])
    return {
        "id": ex_id,
        "name": ex_name,
        "members": [int(m) for m in members.split(",") if m.strip()],
        "bootstrap": bootstrap,
    }


def to_spec(g: dict) -> str:
    members = ",".join(str(m) for m in g.get("members") or [])
    return f"{g['id']}:{g.get('name') or g['id']}:{members}:{g.get('bootstrap')}"


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        print(__doc__, file=sys.stderr)
        return 1
    cmd, path = argv[1], argv[2]
    if cmd == "specs":
        print(";".join(to_spec(g) for g in load(path)))
    elif cmd == "add":
        if len(argv) < 4:
            raise SystemExit("用法: extra_groups.py add <file> <spec>")
        spec = parse_spec(argv[3])
        groups = [g for g in load(path) if g["id"] != spec["id"]]
        groups.append(spec)
        dump(path, groups)
    elif cmd == "remove":
        if len(argv) < 4:
            raise SystemExit("用法: extra_groups.py remove <file> <group_id>")
        groups = [g for g in load(path) if g["id"] != argv[3]]
        dump(path, groups)
    elif cmd == "ids":
        print(" ".join(g["id"] for g in load(path)))
    else:
        raise SystemExit(f"未知子命令：{cmd}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))