# 切文件夹，系统里关了动画：switch.sh 的「画完」把过渡动画也算在里面，有动画的程序看起来慢；关掉以后
# 剩下的就是读目录、排版、画出来用的时间，各家才能直接比。参数：目录
source /bench/src/scenarios/switch.sh
measure() {
    turn_off_animations
    measure_switch "$@"
}
