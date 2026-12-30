#!/usr/bin/env bash
# 主机上跑一种条件的整个矩阵：bench/matrix.sh amd|nvidia|software [程序…]
# 每次测量一个新容器（bench/run.sh）。同一轮里各家挨着跑（ABC ABC），主机状态的漂移摊到各家身上；
# 跑完的测量有 done 标记，中断后再跑从没做完的接着来。进度写在结果目录的 progress.log。
set -uo pipefail
src=$(cd "$(dirname "$0")" && pwd)
gpu=$1
shift
apps=("$@")
[ ${#apps[@]} -gt 0 ] || apps=(bennu dolphin nautilus thunar nemo caja pcmanfm-qt cosmic-files strata flux yazi ranger)
results=${BENCH_RESULTS:-$HOME/.cache/bennu-bench/results}
mkdir -p "$results/$gpu"
log() { echo "$(date '+%F %T') $*" | tee -a "$results/$gpu/progress.log"; }

# 场景 标签 参数…（标签区分同一场景的不同目录和第几次）
jobs=()
for rep in 1 2 3; do
    [ "$rep" = 1 ] && jobs+=(
        "startup warm tiny list 10 0"
        "startup cold tiny list 5 1"
        "startup 100k-warm flat-100k list 5 0"
        "startup 100k-cold flat-100k list 3 1"
        "memory mixed-300-icons mixed-300 icons"
        "memory mixed-300-list mixed-300 list"
        "memory mixed-3k-icons mixed-3k icons"
        "memory mixed-20k-icons mixed-20k icons"
        "memory photos-icons photos-big icons"
        "memory flat-100k-list flat-100k list"
    )
    jobs+=(
        "scroll list-$rep flat-100k list"
        "scroll icons-$rep mixed-3k icons"
        "thumbnails $rep mixed-3k"
        "idle $rep mixed-300"
        "switch $rep switch-20x1000"
        "switch-still $rep switch-20x1000"
        "copy $rep copy-10k"
        "search $rep search-100k"
    )
done

for job in "${jobs[@]}"; do
    read -r scenario label args <<<"$job"
    for app in "${apps[@]}"; do
        out=$results/$gpu/$scenario/$app/$label
        [ -f "$out/done" ] && continue
        log "start $scenario $app $label"
        timeout 1200 "$src/run.sh" "$gpu" bash /bench/src/measure.sh "$scenario" "$app" "$label" $args \
            > "$results/$gpu/last-run.log" 2>&1
        status=$?
        mkdir -p "$out"
        cp "$results/$gpu/last-run.log" "$out/container.log"
        echo "$status" > "$out/done"
        log "done  $scenario $app $label status=$status"
    done
done
log "matrix finished"
