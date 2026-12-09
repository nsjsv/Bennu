#!/usr/bin/env bash
# 容器里一次测量的入口：bench/run.sh 条件 bash /bench/src/measure.sh 场景 程序 第几次 [场景参数…]
# 每次测量一个新容器，设置、缓存、D-Bus 后台都是新的。场景脚本 scenarios/<场景>.sh 定义 VIEW 和 measure。
set -uo pipefail
source /bench/src/lib/common.sh
SCENARIO=$1 APP=$2 REP=$3
shift 3
run_dir "$SCENARIO" "$APP" "$REP"
services=
source "/bench/src/apps/$APP.sh"
source "/bench/src/scenarios/$SCENARIO.sh"
prepare_app
measure "$@"
status=$?
cp /tmp/sway.log "$out/" 2>/dev/null
exit "$status"
