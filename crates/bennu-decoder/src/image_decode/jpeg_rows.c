/*
 * 用系统的 libjpeg-turbo 逐行解 JPEG：超大图切块时只占几行的内存（纯 Rust 的解码器只能整张解）；
 * 要缩小时在反变换里就缩（见 bennu_jpeg_choose_scale），熵解码也比纯 Rust 的快几倍。
 *
 * libjpeg 出错时默认调 exit()。这里换成 longjmp 回到本文件的入口函数，转成错误文字返回；
 * setjmp/longjmp 只在本文件和 libjpeg 的 C 帧之间跳，不穿过 Rust（本项目 panic = abort，
 * 遇错就 panic 的解码库会让坏图把程序带崩）。
 */
#include <errno.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <jpeglib.h>

#ifndef JCS_ALPHA_EXTENSIONS
#error "libjpeg-turbo with JCS_EXT_RGBA (1.2.1 or later) is required"
#endif

enum {
    BENNU_JPEG_OK = 0,
    BENNU_JPEG_FAILED = 1,
    /* CMYK/YCCK：libjpeg 不转 RGB，交回整张解码（image 库会转）。 */
    BENNU_JPEG_UNSUPPORTED = 2,
};

struct bennu_jpeg_error {
    struct jpeg_error_mgr base;
    jmp_buf jump;
    char message[JMSG_LENGTH_MAX];
};

struct bennu_jpeg {
    struct jpeg_decompress_struct decompress;
    struct bennu_jpeg_error error;
    FILE *file;
    int started;
};

static void bennu_error_exit(j_common_ptr info) {
    struct bennu_jpeg_error *error = (struct bennu_jpeg_error *)info->err;
    (*info->err->format_message)(info, error->message);
    longjmp(error->jump, 1);
}

/* 数据提前结束这类警告不打印到终端：能解出多少显示多少，和常见看图软件一样。 */
static void bennu_output_message(j_common_ptr info) { (void)info; }

static void copy_message(char *out, size_t out_len, const char *message) {
    if (out_len == 0) {
        return;
    }
    strncpy(out, message, out_len - 1);
    out[out_len - 1] = '\0';
}

static void bennu_jpeg_free(struct bennu_jpeg *jpeg) {
    jpeg_destroy_decompress(&jpeg->decompress);
    if (jpeg->file != NULL) {
        fclose(jpeg->file);
    }
    free(jpeg);
}

/* 打开并读完文件头（连同 EXIF 段，方向在里面），还不开始解码。`*exif` 指向 TIFF 头开始的
 * EXIF 数据（没有时为 NULL），关掉之前一直有效。 */
int bennu_jpeg_open(int fd, struct bennu_jpeg **out, unsigned *width, unsigned *height,
                    const unsigned char **exif, size_t *exif_len, char *message,
                    size_t message_len) {
    static const char EXIF_HEADER[6] = {'E', 'x', 'i', 'f', 0, 0};
    struct bennu_jpeg *jpeg = calloc(1, sizeof(*jpeg));
    if (jpeg == NULL) {
        close(fd);
        copy_message(message, message_len, "out of memory");
        return BENNU_JPEG_FAILED;
    }
    /* 解码进程打不开文件，主程序交来的 fd 是唯一的源；`fd` 归这里，fclose 时关掉。 */
    jpeg->file = fdopen(fd, "rb");
    if (jpeg->file == NULL) {
        copy_message(message, message_len, strerror(errno));
        close(fd);
        free(jpeg);
        return BENNU_JPEG_FAILED;
    }
    jpeg->decompress.err = jpeg_std_error(&jpeg->error.base);
    jpeg->error.base.error_exit = bennu_error_exit;
    jpeg->error.base.output_message = bennu_output_message;
    if (setjmp(jpeg->error.jump)) {
        copy_message(message, message_len, jpeg->error.message);
        bennu_jpeg_free(jpeg);
        return BENNU_JPEG_FAILED;
    }
    jpeg_create_decompress(&jpeg->decompress);
    jpeg_stdio_src(&jpeg->decompress, jpeg->file);
    jpeg_save_markers(&jpeg->decompress, JPEG_APP0 + 1, 0xFFFF);
    jpeg_read_header(&jpeg->decompress, TRUE);
    if (jpeg->decompress.jpeg_color_space == JCS_CMYK
        || jpeg->decompress.jpeg_color_space == JCS_YCCK) {
        copy_message(message, message_len, "CMYK JPEG");
        bennu_jpeg_free(jpeg);
        return BENNU_JPEG_UNSUPPORTED;
    }
    *exif = NULL;
    *exif_len = 0;
    for (jpeg_saved_marker_ptr marker = jpeg->decompress.marker_list; marker != NULL;
         marker = marker->next) {
        if (marker->marker == JPEG_APP0 + 1 && marker->data_length > sizeof(EXIF_HEADER)
            && memcmp(marker->data, EXIF_HEADER, sizeof(EXIF_HEADER)) == 0) {
            *exif = marker->data + sizeof(EXIF_HEADER);
            *exif_len = marker->data_length - sizeof(EXIF_HEADER);
            break;
        }
    }
    *width = jpeg->decompress.image_width;
    *height = jpeg->decompress.image_height;
    *out = jpeg;
    return BENNU_JPEG_OK;
}

/* 定下按多大解，输出每像素 4 字节 RGBA（灰度也转成 RGBA）。JPEG 按 8×8 块存频率系数，libjpeg 只对
 * 低频那几个做反变换就直接得到 n/8 大小：取每边都不小于 `min_width`×`min_height` 的最小一档，
 * 1.08 亿像素的照片做缩略图不用先解出整图。要原尺寸（切块）时给原图大小。只用 1、2、4、8 这几档：
 * 别的档没有向量指令写的反变换，不比高一档再按面积缩快，还更糊。
 * `*held_bytes`：分几遍存的（渐进式）要先把整张的系数读进内存才出得了第一行，占这么多；一遍存完的是 0。 */
int bennu_jpeg_choose_scale(struct bennu_jpeg *jpeg, unsigned min_width, unsigned min_height,
                            unsigned *width, unsigned *height, unsigned long long *held_bytes,
                            char *message, size_t message_len) {
    struct jpeg_decompress_struct *decompress = &jpeg->decompress;
    if (setjmp(jpeg->error.jump)) {
        copy_message(message, message_len, jpeg->error.message);
        return BENNU_JPEG_FAILED;
    }
    unsigned num = 1;
    /* libjpeg 自己也是这样向上取整算缩放后的大小。 */
    while (num < 8
           && ((decompress->image_width * num + 7) / 8 < min_width
               || (decompress->image_height * num + 7) / 8 < min_height)) {
        num *= 2;
    }
    decompress->scale_num = num;
    decompress->scale_denom = 8;
    decompress->out_color_space = JCS_EXT_RGBA;
    jpeg_calc_output_dimensions(decompress);
    *width = decompress->output_width;
    *height = decompress->output_height;
    *held_bytes = 0;
    if (jpeg_has_multiple_scans(decompress)) {
        for (int i = 0; i < decompress->num_components; i++) {
            const jpeg_component_info *component = &decompress->comp_info[i];
            *held_bytes += (unsigned long long)component->width_in_blocks
                           * component->height_in_blocks * sizeof(JBLOCK);
        }
    }
    return BENNU_JPEG_OK;
}

/* 行计数放在不调 setjmp 的函数里：libjpeg 出错 longjmp 回来时，调 setjmp 的函数里在 setjmp 之后改过的局部变量
 * 值不确定（GCC 的 -Wclobbered 说的就是这个），这个函数的栈帧那时已经没了，没有这种变量。 */
static __attribute__((noinline)) unsigned read_rows(struct bennu_jpeg *jpeg, unsigned char *rgba,
                                                    unsigned max_rows) {
    struct jpeg_decompress_struct *decompress = &jpeg->decompress;
    if (!jpeg->started) {
        jpeg_start_decompress(decompress);
        jpeg->started = 1;
    }
    size_t stride = (size_t)decompress->output_width * 4;
    unsigned rows = 0;
    while (rows < max_rows && decompress->output_scanline < decompress->output_height) {
        JSAMPROW row = rgba + (size_t)rows * stride;
        rows += jpeg_read_scanlines(decompress, &row, 1);
    }
    return rows;
}

/* 接着往下解，最多 `max_rows` 行写进 `rgba`（每行宽×4 字节，行紧挨着）。读完了 `*rows_read` 为 0。
 * 出错后这个对象不能再用，只能关掉。 */
int bennu_jpeg_read_rows(struct bennu_jpeg *jpeg, unsigned char *rgba, unsigned max_rows,
                         unsigned *rows_read, char *message, size_t message_len) {
    if (setjmp(jpeg->error.jump)) {
        copy_message(message, message_len, jpeg->error.message);
        return BENNU_JPEG_FAILED;
    }
    *rows_read = read_rows(jpeg, rgba, max_rows);
    return BENNU_JPEG_OK;
}

void bennu_jpeg_close(struct bennu_jpeg *jpeg) {
    if (jpeg != NULL) {
        bennu_jpeg_free(jpeg);
    }
}
