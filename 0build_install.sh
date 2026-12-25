#!/usr/bin/env bash
# 极简视频播放器：构建 Release、可选 portable 和 Microsoft Store MSIX。
#
#   ./0build_install.sh              # 完整流程：编译 → MSIX
#   ./0build_install.sh --portable   # 在上述流程中额外生成免安装目录和 ZIP
#   ./0build_install.sh --no-build --portable --skip-msix
#                                     # 复用已有 EXE，只重新打 portable
#   ./0build_install.sh --no-build   # 跳过编译，使用已有 Release EXE 打 MSIX
#   ./0build_install.sh --skip-msix  # 不打 MSIX；指定 --portable 时仍打 portable
#   ./0build_install.sh 0.0.1        # 指定 MSIX 版本（自动补成四段式）
#
# MSIX 使用 Store/极简视频播放器/identity.json 里的微软商店身份，默认不签名（商店会重新签名）；
# 本地侧载测试请用 bash 'build_msix[极简视频播放器].sh' --sign 生成自签包。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

PRODUCT="极简视频播放器"
NO_BUILD=0
SKIP_MSIX=0
WANT_PORTABLE=0
SIGN_ARG=""
APP_VER=""

usage() {
  sed -n '2,13p' "$0"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) NO_BUILD=1; shift ;;
    --skip-msix) SKIP_MSIX=1; shift ;;
    --portable) WANT_PORTABLE=1; shift ;;
    --sign|--no-sign) SIGN_ARG="$1"; shift ;;
    -h|--help) usage; exit 0 ;;
    [0-9]*.[0-9]*) APP_VER="$1"; shift ;;
    *) echo "未知参数: $1" >&2; usage; exit 1 ;;
  esac
done

if ! command -v cargo >/dev/null 2>&1; then
  echo "错误: 未找到 cargo，请先安装 Rust 工具链" >&2
  exit 1
fi

if [[ "$NO_BUILD" -eq 0 ]]; then
  echo "==> 编译 Release ..."
  cargo build --release
else
  echo "==> 跳过编译 (--no-build)"
fi

if [[ ! -f "$ROOT/target/release/FreeMediaPlayer.exe" ]]; then
  echo "错误: 缺少 target/release/FreeMediaPlayer.exe，请先构建 Release" >&2
  exit 1
fi

if [[ "$WANT_PORTABLE" -eq 1 ]]; then
  PS_EXE="${POWERSHELL_EXE:-powershell.exe}"
  if ! command -v "$PS_EXE" >/dev/null 2>&1; then
    echo "错误: 未找到 Windows PowerShell，无法生成 portable ZIP" >&2
    exit 1
  fi
  UTILS_WIN="$(cygpath -w "$ROOT/utils" 2>/dev/null || echo "$ROOT/utils")"
  portable_args=(-NoProfile -ExecutionPolicy Bypass -File "$UTILS_WIN\\pack_portable.ps1" -Product "$PRODUCT")
  if [[ -n "$APP_VER" ]]; then
    portable_args+=(-Version "$APP_VER")
  fi
  echo "==> 打包免安装 portable ($PRODUCT) ..."
  "$PS_EXE" "${portable_args[@]}"
fi

if [[ "$SKIP_MSIX" -eq 0 ]]; then
  args=(--no-build --product "$PRODUCT")
  if [[ -n "$SIGN_ARG" ]]; then
    args+=("$SIGN_ARG")
  fi
  if [[ -n "$APP_VER" ]]; then
    args+=("$APP_VER")
  fi

  echo "==> 打包 Microsoft Store MSIX ($PRODUCT) ..."
  bash "$ROOT/utils/msix_engine.sh" "${args[@]}"
else
  echo "==> 已跳过 MSIX (--skip-msix)"
fi

echo
echo "==> 完成。EXE: target/release/FreeMediaPlayer.exe"
if [[ "$WANT_PORTABLE" -eq 1 ]]; then
  echo "    Portable: Pack/Output/01_portable/"
fi
if [[ "$SKIP_MSIX" -eq 0 ]]; then
  echo "    MSIX: Pack/$PRODUCT/Output/"
  echo "    上架前请核对 Store/$PRODUCT/identity.json 的 Partner Center 身份。"
fi
