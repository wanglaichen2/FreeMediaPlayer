#!/usr/bin/env bash
# 免费视频播发器 —— 商店 MSIX 入口（产物：Pack/免费视频播发器/Output/*.msix）
#
#   ./build_msix[免费视频播发器].sh
#   ./build_msix[免费视频播发器].sh --no-build
#   ./build_msix[免费视频播发器].sh --sign        # 本地侧载测试（自签）
#
# 默认不签名：提交微软商店时由微软重新签名。
# 商店身份与商品名配置：Store/免费视频播发器/（identity.json 注册后替换占位身份）。
set -euo pipefail
cd "$(dirname "$0")"
exec bash utils/msix_engine.sh --product "免费视频播发器" "$@"
