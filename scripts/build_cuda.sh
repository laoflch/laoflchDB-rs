#!/bin/bash
# 在 laoflchdb-build24 容器内编译 laoflchdb（CUDA 版）
# 用法（宿主 WSL）：docker exec laoflchdb-build24 /workspace/rust_space/laoflchDB-rust/scripts/build_cuda.sh [log路径]
#
# 说明：
#   /opt/nvccbin  —— 真 nvcc + cicc/cudafe++/ptxas/nvlink/fatbinary，不含 toolkit 的 gcc/g++ 包装脚本
#   /opt/gcc12/ccbin —— g++-12 包装器（nvcc 12.0 不支持 gcc-13 + glibc 2.39 的 _Float32）
set -euo pipefail

export HOME=/home/laoflch
export PATH=/home/laoflch/.cargo/bin:/opt/nvccbin:/opt/gcc12:$PATH
export NVCC=/opt/nvccbin/nvcc
export NVCC_APPEND_FLAGS="-ccbin /opt/gcc12/ccbin"

cd /workspace/rust_space/laoflchDB-rust
source local.env >/dev/null 2>&1 || true

export CLANG_PATH=/usr/bin/clang
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
export BINDGEN_EXTRA_CLANG_ARGS="-I/usr/include -I/usr/include/x86_64-linux-gnu"

LOG="${1:-/workspace/rust_space/laoflchDB-rust/build.log}"
cargo build --release --features cuda >"$LOG" 2>&1
echo "---- 编译结束 ----"
tail -3 "$LOG"
ls -l --time-style=+%F_%H:%M target/release/laoflchdb
