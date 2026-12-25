#!/usr/bin/env bash
# 极简视频播放器：编译 Release 并调用 Windows SDK 生成 MSIX。
#
# 用法:
#   bash utils/msix_engine.sh [--no-build] [--sign|--no-sign] [--product 商品名] [0.0.1]
#   bash 'build_msix[极简视频播放器].sh' [--no-build] [--sign|--no-sign] [0.0.1]
#
# 身份优先取自 Store/<产品>/identity.local.json（正式身份，已 git 忽略，仅存本地）；
# 没有该文件时回退到仓库内的占位 identity.json。
# 默认不签名：提交商店时微软会重新签名；本地侧载测试用 --sign 生成自签证书。
#
# 产物：Pack/<产品>/Output/FreeMediaPlayer_<四段式版本>_x64.msix
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

UTILS="$ROOT/utils"
NO_BUILD=0
SIGN_MODE="auto"
PRODUCT="${MSIX_PRODUCT:-极简视频播放器}"
APP_VER="${MSIX_VERSION:-}"

usage() {
  sed -n '2,12p' "$0"
}

normalize_version() {
  local value="$1"
  local parts
  IFS='.' read -r -a parts <<< "$value"
  case "${#parts[@]}" in
    1) value="${parts[0]}.0.0.0" ;;
    2) value="${parts[0]}.${parts[1]}.0.0" ;;
    3) value="${parts[0]}.${parts[1]}.${parts[2]}.0" ;;
    4) ;;
    *) echo "错误: MSIX 版本必须是四段式，例如 0.0.1.0（当前 $value）" >&2; exit 1 ;;
  esac
  if [[ ! "$value" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "错误: MSIX 版本必须是数字四段式（当前 $value）" >&2
    exit 1
  fi
  printf '%s' "$value"
}

while [[ $# -gt 0 ]]; do
  case "$(echo "$1" | tr '[:upper:]' '[:lower:]')" in
    --no-build|nobuild) NO_BUILD=1 ;;
    --sign) SIGN_MODE="yes" ;;
    --no-sign|nosign|--store|store) SIGN_MODE="no" ;;
    --product)
      shift
      if [[ $# -eq 0 ]]; then echo "错误: --product 需要参数" >&2; exit 1; fi
      PRODUCT="$1"
      ;;
    -h|--help) usage; exit 0 ;;
    [0-9]*.[0-9]*) APP_VER="$1" ;;
    *) echo "错误: 未知参数 $1" >&2; usage; exit 1 ;;
  esac
  shift
done

if ! command -v cargo >/dev/null 2>&1; then
  echo "错误: 未找到 cargo，请先安装 Rust 工具链" >&2
  exit 1
fi

if [[ -z "$APP_VER" ]]; then
  APP_VER="$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
fi
APP_VER="$(normalize_version "$APP_VER")"

if [[ ! -d "$ROOT/Store/$PRODUCT" ]]; then
  echo "错误: 缺少产品配置 Store/$PRODUCT" >&2
  exit 1
fi
if [[ ! -f "$ROOT/Store/$PRODUCT/identity.json" ]]; then
  echo "错误: 缺少 Store/$PRODUCT/identity.json" >&2
  exit 1
fi

# 微软商店要求四段式版本的主版本号不能为 0、第四段必须为 0，提交前请自行确认。
if [[ "${APP_VER%%.*}" -eq 0 ]]; then
  echo "[WARN] 包版本 $APP_VER 的主版本号为 0：微软商店要求主版本号不能为 0，提交可能被拒；本地侧载安装不受影响。" >&2
fi

if [[ "$NO_BUILD" -eq 0 ]]; then
  echo "==> 构建 Release ..."
  cargo build --release
else
  echo "==> 跳过编译 (--no-build)"
fi

if [[ ! -f "$ROOT/target/release/FreeMediaPlayer.exe" ]]; then
  echo "错误: 缺少 target/release/FreeMediaPlayer.exe" >&2
  exit 1
fi

win_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w "$1"
  elif command -v wslpath >/dev/null 2>&1; then
    wslpath -w "$1"
  else
    printf '%s' "$1"
  fi
}

PS_EXE="${POWERSHELL_EXE:-powershell.exe}"
if ! command -v "$PS_EXE" >/dev/null 2>&1; then
  if command -v powershell >/dev/null 2>&1; then
    PS_EXE="powershell"
  else
    echo "错误: 未找到 Windows PowerShell，无法调用 MakeAppx" >&2
    exit 1
  fi
fi

PRODUCT_FILE="$UTILS/.product.txt"
printf '%s\n' "$PRODUCT" >"$PRODUCT_FILE"
cleanup() {
  rm -f "$PRODUCT_FILE"
}
trap cleanup EXIT

UTILS_WIN="$(win_path "$UTILS")"
PRODUCT_FILE_WIN="$(win_path "$PRODUCT_FILE")"

echo "[INFO] Product=$PRODUCT version=$APP_VER sign=$SIGN_MODE"
"$PS_EXE" -NoProfile -ExecutionPolicy Bypass \
  -File "$UTILS_WIN\\pack_msix.ps1" \
  -Version "$APP_VER" \
  -SignMode "$SIGN_MODE" \
  -ProductFile "$PRODUCT_FILE_WIN"

MSIX="$(ls -1 "$ROOT/Pack/$PRODUCT/Output/"*"_${APP_VER}_x64.msix" 2>/dev/null | head -n 1 || true)"
if [[ -z "$MSIX" || ! -f "$MSIX" ]]; then
  echo "错误: MSIX 未生成: Pack/$PRODUCT/Output/*_${APP_VER}_x64.msix" >&2
  exit 1
fi

echo "[OK] $MSIX"
echo "[INFO] 商店产物目录: Pack/$PRODUCT/Output/"
