#!/usr/bin/env bash
# 在容器里生成测试文件到 /corpus（主机上的 BENCH_CORPUS）。基础文件只生成一份，各目录用 reflink 复制
# （btrfs、XFS 上不占额外空间；别的文件系统退回普通复制）。已经有的目录跳过，可以重复跑。
# 用法：bench/run.sh software bash /bench/src/corpus.sh
set -euo pipefail
root=/corpus
base=$root/base
mkdir -p "$base"
cd "$base"
log() { echo "[$(date +%T)] $*"; }

if [ ! -f .images-done ]; then
    log images
    magick -seed 1 -size 800x600 plasma:fractal seed.png
    for spec in 1600x1200 3000x2000 4000x3000 6000x4000 8000x6000 12000x9000; do
        magick seed.png -resize "${spec}!" -seed 1 -attenuate 0.4 +noise Gaussian -quality 88 "photo-$spec.jpg"
    done
    magick seed.png -resize 1920x1080! -quality 90 screenshot-1080.png
    magick seed.png -resize 3840x2160! screenshot-4k.png
    magick seed.png -resize 8000x8000! -alpha set -channel A -evaluate set 70% +channel huge-alpha-8000.png
    magick seed.png -resize 2000x1500! -quality 85 picture.webp
    magick seed.png -resize 4000x3000! -compress lzw scan.tif
    magick seed.png -resize 1200x900! picture.bmp
    magick seed.png -resize 3000x2000! -quality 80 photo.heic
    magick -delay 5 seed.png -resize 400x300! \( +clone -rotate 10 \) \( +clone -rotate 10 \) \( +clone -rotate 10 \) \
        \( +clone -rotate 10 \) \( +clone -rotate 10 \) \( +clone -rotate 10 \) \( +clone -rotate 10 \) -loop 0 animated.gif
    cat > drawing.svg <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"><rect width="800" height="600" fill="#2a4"/><circle cx="400" cy="300" r="200" fill="#fc3"/><text x="40" y="80" font-size="48" font-family="sans-serif">示例 SVG text</text></svg>
SVG
    touch .images-done
fi

if [ ! -f .docs-done ]; then
    log documents
    magick photo-1600x1200.jpg photo-3000x2000.jpg screenshot-1080.png photo-1600x1200.jpg screenshot-1080.png \
        photo-3000x2000.jpg photo-1600x1200.jpg screenshot-1080.png -quality 80 album-8pages.pdf
    python3 - <<'PY'
import json, random, sysconfig
random.seed(1)
words = "states value index preview memory folder archive image document search thread render cache".split()
with open("server.log", "w") as f:
    for i in range(200000):
        f.write(f"2026-11-16T10:{i%60:02d}:{i%60:02d} INFO worker-{i%8} {' '.join(random.choices(words, k=8))}\n")
with open("table.csv", "w") as f:
    f.write("id,name,score,comment\n")
    for i in range(300000):
        f.write(f"{i},{random.choice(words)},{random.random():.5f},{' '.join(random.choices(words, k=5))}\n")
json.dump([{"id": i, "tags": random.choices(words, k=4), "value": random.random()} for i in range(60000)], open("data.json", "w"))
code = open(sysconfig.get_path("stdlib") + "/argparse.py").read()
for name in ["main.py", "lib.rs", "app.ts", "notes.md", "readme.txt", "config.toml", "query.sql", "style.css"]:
    open(name, "w").write(code * 4)
PY
    magick -size 1240x1754 xc:white -font DejaVu-Sans -pointsize 28 -annotate +60+100 @readme.txt text-page.png 2>/dev/null \
        || magick -size 1240x1754 xc:white text-page.png
    magick $(printf 'text-page.png %.0s' $(seq 20)) -quality 60 report-20pages.pdf
    rm -f text-page.png
    touch .docs-done
fi

if [ ! -f .media-done ]; then
    log media
    ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i sine=frequency=440 -t 10 -c:v libx264 -preset veryfast -c:a aac clip-1080p.mp4
    ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=1280x720:rate=30 -t 8 -c:v libvpx-vp9 -b:v 1M clip-720p.webm
    ffmpeg -loglevel error -y -i clip-1080p.mp4 -c copy clip.mkv
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=330:duration=60 -c:a libmp3lame -b:a 192k song.mp3
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=550:duration=60 song.flac
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=660:duration=60 -c:a libvorbis song.ogg
    touch .media-done
fi

if [ ! -f .archives-done ]; then
    log archives
    mkdir -p pack && cp main.py lib.rs notes.md data.json photo-1600x1200.jpg screenshot-1080.png pack/
    for i in $(seq 1 300); do echo "entry $i" > "pack/item-$i.txt"; done
    7z a -bd -y bundle.7z pack >/dev/null
    tar czf bundle.tar.gz pack
    (cd pack && zip -qr ../bundle.zip .)
    7z a -tzip -bd -y photos.zip photo-4000x3000.jpg photo-6000x4000.jpg screenshot-4k.png >/dev/null
    rm -rf pack
    touch .archives-done
fi

# 混合目录：按顺序循环取基础文件，名字带编号，每 100 个放一个子文件夹。
mapfile -t files < <(find "$base" -maxdepth 1 -type f ! -name '.*' ! -name 'seed.png' | sort)
spread() {
    local dir=$1 count=$2
    [ -d "$dir" ] && return
    log "spread $dir ($count files)"
    mkdir -p "$dir.part"
    for ((i = 0; i < count; i++)); do
        local source=${files[i % ${#files[@]}]}
        cp --reflink=auto "$source" "$dir.part/$(printf '%06d' "$i")-$(basename "$source")"
        if (( i % 100 == 0 )); then mkdir -p "$dir.part/folder-$(printf '%04d' $((i / 100)))"; fi
    done
    mv "$dir.part" "$dir"
}
spread "$root/mixed-300" 300
spread "$root/mixed-3k" 3000
spread "$root/mixed-20k" 20000

if [ ! -d "$root/photos-big" ]; then
    log photos-big
    mkdir -p "$root/photos-big.part"
    i=0
    for round in 1 2 3 4 5; do
        for source in "$base"/photo-*.jpg "$base"/screenshot-4k.png "$base"/huge-alpha-8000.png "$base"/scan.tif "$base"/picture.webp; do
            i=$((i + 1)); cp --reflink=auto "$source" "$root/photos-big.part/$(printf '%03d' $i)-$(basename "$source")"
        done
    done
    mv "$root/photos-big.part" "$root/photos-big"
fi

# 小文件的几棵树用 Python 一次写完，比逐个起进程快几十倍。
python3 - "$root" <<'PY'
import os, random, sys
root = sys.argv[1]

def build(name, fill):
    final = f"{root}/{name}"
    if os.path.isdir(final):
        return
    print(f"[build] {name}", flush=True)
    part = final + ".part"
    os.makedirs(part, exist_ok=True)
    fill(part)
    os.rename(part, final)

def tiny(d):  # 启动用的小目录
    for i in range(5):
        open(f"{d}/note-{i}.txt", "w").write(f"note {i}\n")

def flat_100k(d):  # 10 万个小文件平铺在一个目录里
    for i in range(100000):
        open(f"{d}/note-{i:06d}.txt", "w").write(f"note {i}\n")

def switch_20x1000(d):  # 切文件夹：20 个子文件夹各 1000 个文件
    for f in range(20):
        sub = f"{d}/folder-{f:02d}"
        os.mkdir(sub)
        for i in range(1000):
            open(f"{sub}/file-{i:04d}.txt", "w").write(f"{f} {i}\n")

def copy_10k(d):  # 复制：1 万个 0–64 KB 的文件，大小固定种子随机
    rng = random.Random(1)
    block = os.urandom(65536)
    for i in range(10000):
        open(f"{d}/item-{i:05d}.bin", "wb").write(block[:rng.randrange(65537)])

def search_tree(d):  # 搜索：10 万个文件分在 4 层目录里；名字里带 needle 的正好 100 个
    rng = random.Random(1)
    words = "alpha beta gamma delta report draft photo backup notes music video config build cache".split()
    hits = set(rng.sample(range(100000), 100))
    for i in range(100000):
        sub = f"{d}/{i // 25000:02d}/{i // 2500 % 10:02d}/{i // 250 % 10:02d}"
        if i % 250 == 0:
            os.makedirs(sub, exist_ok=True)
        stem = "-".join(rng.choices(words, k=2))
        name = f"{stem}-needle-{i:06d}.txt" if i in hits else f"{stem}-{i:06d}.txt"
        open(f"{sub}/{name}", "w").write(f"{i}\n")

build("tiny", tiny)
build("flat-100k", flat_100k)
build("switch-20x1000", switch_20x1000)
build("copy-10k", copy_10k)
build("search-100k", search_tree)
PY
log done
du -sh "$base"
for d in "$root"/*/; do printf '%s %s\n' "$(find "$d" -type f | wc -l)" "$d"; done
