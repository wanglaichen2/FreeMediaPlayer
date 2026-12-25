#!/usr/bin/env bash
# 准备 Rust 依赖并构建极简视频播放器 Release 可执行文件（不生成安装包）。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

if ! command -v cargo >/dev/null 2>&1; then
  echo "错误: 未找到 cargo，请先安装 Rust 工具链" >&2
  exit 1
fi

echo "==> 获取 Rust 依赖 ..."
cargo fetch

echo "==> 构建 Release 可执行文件 ..."
cargo build --release

echo "==> 构建完成: target/release/FreeMediaPlayer.exe"
