#!/usr/bin/env python3
"""一次性改造脚本：raw_registry -> node_registry，access 节点写入注册表（a\\0 前缀）。"""
import pathlib
import re

root = pathlib.Path(__file__).resolve().parents[1]

# 1. data 节点配置：组名统一改 node_registry（含注释）
for i in range(1, 6):
    p = root / "config" / f"prod_data_node{i}.yaml"
    text = p.read_text(encoding="utf-8").replace("raw_registry", "node_registry")
    p.write_text(text, encoding="utf-8")

# 2. access 节点配置：组名替换 + 追加注册块（node_id / advertise_addr / raft_registry）
for i in range(1, 4):
    p = root / "config" / f"prod_access_node{i}.yaml"
    text = p.read_text(encoding="utf-8").replace("raw_registry", "node_registry")
    if "advertise_addr" not in text:
        block = f"""  # 接入节点注册到 node_registry（键前缀 a\\0），与数据节点 d\\0 区分
  node_id: {i}
  advertise_addr: "s3-access-{i}:19001"
  raft_registry:
    endpoints:
      - "raft-node-1:29999"
      - "raft-node-2:29999"
      - "raft-node-3:29999"
      - "raft-node-4:29999"
      - "raft-node-5:29999"
    group_id: "node_registry"
    register_interval_secs: 10
"""
        text = re.sub(
            r"(  vnodes_per_node: 128\n)",
            r"\1" + block,
            text,
            count=1,
        )
    p.write_text(text, encoding="utf-8")

# 3. Raft 额外组定义：组 id / 名称改为 node_registry
p = root / "deploy_raft" / "extra_groups.conf"
text = p.read_text(encoding="utf-8").replace(
    "raw_registry:raw_registry:", "node_registry:node_registry:"
)
p.write_text(text, encoding="utf-8")

# 4. 示例配置注释同步
p = root / "config" / "prod.yaml"
p.write_text(
    p.read_text(encoding="utf-8").replace("raw_registry", "node_registry"),
    encoding="utf-8",
)
print("done")
