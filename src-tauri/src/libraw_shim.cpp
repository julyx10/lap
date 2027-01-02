#include "libraw/libraw.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <new>
#include <string>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <io.h>
#include <windows.h>
#else
#include <stdio.h>
#include <sys/stat.h>
#include <sys/types.h>
#endif

namespace {

// Prefix-cached + sliding-window streaming datastream for LibRaw.
// Reads the first 256 KiB in a single sequential read so TIFF/EXIF/MakerNote
// seeks (and typical medium embedded previews) execute in memory without
// repeated SMB/NAS round-trips or full-file sensor reads.
class LapCachedFileDatastream : public LibRaw_abstract_datastream {
 public:
  static constexpr size_t kPrefixBytes = 256 * 1024;
  static constexpr size_t kDefaultWindowBytes = 64 * 1024;
  static constexpr size_t kUnpackWindowBytes = 2 * 1024 * 1024;
  static constexpr INT64 kMaxPreloadBytes = 128 * 1024 * 1024;

  explicit LapCachedFileDatastream(const char *utf8_path) {
    if (!utf8_path || !utf8_path[0]) {
      return;
    }
    utf8_name_ = utf8_path;
#ifdef _WIN32
    int wlen = MultiByteToWideChar(CP_UTF8, 0, utf8_path, -1, nullptr, 0);
    if (wlen <= 0) {
      return;
    }
    std::vector<wchar_t> wbuf(static_cast<size_t>(wlen));
    if (MultiByteToWideChar(CP_UTF8, 0, utf8_path, -1, wbuf.data(), wlen) <= 0) {
      return;
    }
#ifdef LIBRAW_WIN32_UNICODEPATHS
    wide_name_ = wbuf.data();
#endif
    f_ = _wfopen(wbuf.data(), L"rb");
#else
    f_ = std::fopen(utf8_path, "rb");
#endif
    if (!f_) {
      return;
    }
#ifdef _WIN32
    file_size_ = _filelengthi64(_fileno(f_));
    if (file_size_ < 0) {
      std::fclose(f_);
      f_ = nullptr;
      file_size_ = 0;
      return;
    }
#else
    struct stat st;
    if (fstat(fileno(f_), &st) != 0 || st.st_size < 0) {
      std::fclose(f_);
      f_ = nullptr;
      file_size_ = 0;
      return;
    }
    file_size_ = static_cast<INT64>(st.st_size);
#endif
    valid_ = true;
    size_t to_prefetch = static_cast<size_t>(
        std::min<INT64>(file_size_, static_cast<INT64>(kPrefixBytes)));
    if (to_prefetch > 0) {
      prefix_.resize(to_prefetch);
      size_t got = std::fread(prefix_.data(), 1, to_prefetch, f_);
      prefix_.resize(got);
      phys_pos_ = static_cast<INT64>(got);
      sync_prefix_view();
    }
  }

  ~LapCachedFileDatastream() override {
    if (f_) {
      std::fclose(f_);
      f_ = nullptr;
    }
  }

  // Preloads the remaining RAW sensor payload in a single sequential read before
  // `libraw_unpack` so Huffman bitstream decoders (`get_char` called 10M-60M times)
  // execute directly from contiguous RAM without repeated 64 KiB SMB/NAS reads.
  void prepare_for_unpack() {
    if (!f_ || file_size_ <= prefix_size_) {
      return;
    }
    if (file_size_ <= kMaxPreloadBytes) {
      size_t old_len = static_cast<size_t>(prefix_size_);
      size_t target_len = static_cast<size_t>(file_size_);
      try {
        prefix_.resize(target_len);
      } catch (const std::bad_alloc &) {
        prefix_.resize(old_len);
        sync_prefix_view();
        window_capacity_ = kUnpackWindowBytes;
        return;
      }
      size_t rem = target_len - old_len;
      size_t got = phys_read_at(prefix_size_, prefix_.data() + old_len, rem);
      prefix_.resize(old_len + got);
      sync_prefix_view();
      if (prefix_size_ == file_size_) {
        std::fclose(f_);
        f_ = nullptr;
        window_.clear();
        window_.shrink_to_fit();
        window_start_ = -1;
        window_len_ = 0;
      }
    } else {
      window_capacity_ = kUnpackWindowBytes;
    }
  }

  int valid() override { return valid_ ? 1 : 0; }

  INT64 size() override { return file_size_; }

  INT64 tell() override { return pos_; }

  int eof() override { return (hit_eof_ || pos_ >= file_size_) ? 1 : 0; }

  int seek(INT64 o, int whence) override {
    if (!valid_) {
      return -1;
    }
    INT64 target = pos_;
    switch (whence) {
      case SEEK_SET:
        target = o;
        break;
      case SEEK_CUR:
        target = pos_ + o;
        break;
      case SEEK_END:
        target = file_size_ + o;
        break;
      default:
        return 0;
    }
    if (target < 0) {
      target = 0;
    } else if (target > file_size_) {
      target = file_size_;
    }
    pos_ = target;
    hit_eof_ = false;
    return 0;
  }

  int read(void *ptr, size_t sz, size_t nmemb) override {
    if (!valid_) {
      throw LIBRAW_EXCEPTION_IO_EOF;
    }
    if (sz == 0 || nmemb == 0) {
      return 0;
    }
    if (pos_ >= file_size_) {
      hit_eof_ = true;
      return 0;
    }
    INT64 avail = file_size_ - pos_;
    uint64_t avail_u = avail > 0 ? static_cast<uint64_t>(avail) : 0;
    size_t total = 0;
    if (sz > SIZE_MAX / nmemb || static_cast<uint64_t>(sz * nmemb) > avail_u) {
      total = static_cast<size_t>(
          std::min<uint64_t>(avail_u, static_cast<uint64_t>(SIZE_MAX)));
      hit_eof_ = true;
    } else {
      total = sz * nmemb;
    }

    unsigned char *dst = static_cast<unsigned char *>(ptr);
    size_t copied = 0;

    // 1. Serve bytes overlapping the prefetched prefix buffer from RAM.
    if (pos_ < prefix_size_) {
      size_t p_off = static_cast<size_t>(pos_);
      size_t n = std::min(total, static_cast<size_t>(prefix_size_) - p_off);
      std::memcpy(dst, prefix_data_ + p_off, n);
      pos_ += static_cast<INT64>(n);
      copied += n;
    }

    while (copied < total) {
      size_t rem = total - copied;

      // 2. Serve from the sliding window if current pos_ is inside it.
      if (window_len_ > 0 && pos_ >= window_start_ &&
          pos_ < window_start_ + static_cast<INT64>(window_len_)) {
        size_t w_off = static_cast<size_t>(pos_ - window_start_);
        size_t n = std::min(rem, window_len_ - w_off);
        std::memcpy(dst + copied, window_.data() + w_off, n);
        pos_ += static_cast<INT64>(n);
        copied += n;
        continue;
      }

      // 3. Large contiguous reads (e.g. embedded JPEG or RAW sensor strip):
      // read directly into destination in one sequential fread.
      if (rem >= window_capacity_) {
        size_t got = phys_read_at(pos_, dst + copied, rem);
        pos_ += static_cast<INT64>(got);
        copied += got;
        if (got < rem) {
          hit_eof_ = true;
          break;
        }
        continue;
      }

      // 4. Small random reads beyond prefix: fill the sliding window once.
      if (window_.size() < window_capacity_) {
        window_.resize(window_capacity_);
      }
      size_t fill = static_cast<size_t>(std::min<INT64>(
          file_size_ - pos_, static_cast<INT64>(window_capacity_)));
      size_t got = phys_read_at(pos_, window_.data(), fill);
      window_start_ = pos_;
      window_len_ = got;
      if (got == 0) {
        hit_eof_ = true;
        break;
      }
    }

    return static_cast<int>(copied / sz);
  }

  int get_char() override {
    if (pos_ < prefix_size_) {
      return prefix_data_[pos_++];
    }
    return get_char_slow();
  }

  char *gets(char *str, int sz) override {
    if (sz < 1 || !str) {
      return nullptr;
    }
    if (!valid_) {
      throw LIBRAW_EXCEPTION_IO_EOF;
    }
    if (pos_ >= file_size_) {
      hit_eof_ = true;
      return nullptr;
    }
    int idx = 0;
    while (idx < sz - 1 && pos_ < file_size_) {
      int ch = get_char();
      if (ch == EOF) {
        break;
      }
      str[idx++] = static_cast<char>(ch);
      if (ch == '\n') {
        break;
      }
    }
    if (idx == 0) {
      return nullptr;
    }
    str[idx] = '\0';
    return str;
  }

  int scanf_one(const char *fmt, void *val) override {
    if (!valid_) {
      throw LIBRAW_EXCEPTION_IO_EOF;
    }
    char buf[32] = {0};
    INT64 saved = pos_;
    size_t n = 0;
    while (n < sizeof(buf) - 1 && pos_ < file_size_) {
      int ch = get_char();
      if (ch == EOF) {
        break;
      }
      buf[n++] = static_cast<char>(ch);
      if (n > 1 && (ch == 0 || ch == ' ' || ch == '\t' || ch == '\n')) {
        break;
      }
    }
    if (n == 0) {
      return 0;
    }
    buf[n] = '\0';
    int res = std::sscanf(buf, fmt, val);
    if (res <= 0) {
      pos_ = saved;
    }
    return res;
  }

  const char *fname() override {
    return utf8_name_.empty() ? nullptr : utf8_name_.c_str();
  }

#ifdef LIBRAW_WIN32_UNICODEPATHS
  const wchar_t *wfname() override {
    return wide_name_.empty() ? nullptr : wide_name_.c_str();
  }
#endif

 private:
  int raw_seek(INT64 offset, int whence) {
#ifdef _WIN32
    return _fseeki64(f_, offset, whence);
#else
    return fseeko(f_, static_cast<off_t>(offset), whence);
#endif
  }

  void sync_prefix_view() {
    prefix_data_ = prefix_.empty() ? nullptr : prefix_.data();
    prefix_size_ = static_cast<INT64>(prefix_.size());
  }

  int get_char_slow() {
    if (!valid_) {
      throw LIBRAW_EXCEPTION_IO_EOF;
    }
    if (pos_ >= file_size_) {
      hit_eof_ = true;
      return EOF;
    }
    if (window_len_ > 0 && pos_ >= window_start_ &&
        pos_ < window_start_ + static_cast<INT64>(window_len_)) {
      return window_[static_cast<size_t>(pos_++ - window_start_)];
    }
    unsigned char ch = 0;
    if (read(&ch, 1, 1) != 1) {
      return EOF;
    }
    return static_cast<int>(ch);
  }

  size_t phys_read_at(INT64 offset, unsigned char *dst, size_t len) {
    if (!f_) {
      return 0;
    }
    if (phys_pos_ != offset) {
      if (raw_seek(offset, SEEK_SET) != 0) {
        return 0;
      }
      phys_pos_ = offset;
    }
    size_t got = std::fread(dst, 1, len, f_);
    phys_pos_ += static_cast<INT64>(got);
    return got;
  }

  FILE *f_ = nullptr;
  bool valid_ = false;
  INT64 file_size_ = 0;
  INT64 pos_ = 0;
  INT64 phys_pos_ = 0;
  std::vector<unsigned char> prefix_;
  const unsigned char *prefix_data_ = nullptr;
  INT64 prefix_size_ = 0;
  std::vector<unsigned char> window_;
  size_t window_capacity_ = kDefaultWindowBytes;
  INT64 window_start_ = -1;
  size_t window_len_ = 0;
  bool hit_eof_ = false;
  std::string utf8_name_;
#ifdef LIBRAW_WIN32_UNICODEPATHS
  std::wstring wide_name_;
#endif
};

struct LapRawSession {
  libraw_data_t *raw = nullptr;
  std::unique_ptr<LapCachedFileDatastream> stream;
};

libraw_data_t *unwrap_raw(void *handle) {
  auto *session = static_cast<LapRawSession *>(handle);
  return session ? session->raw : nullptr;
}

}  // namespace

extern "C" {

struct LapLibRawThumbInfo {
  int is_jpeg;
  unsigned short width;
  unsigned short height;
  unsigned int len;
  int flip;
};

struct LapLibRawImage {
  unsigned char *data;
  void *owner;
  unsigned int len;
  int format;
  unsigned short width;
  unsigned short height;
  unsigned short colors;
  unsigned short bits;
  int flip;
};

struct LapLibRawMeta {
  // Camera info (imgdata.idata)
  char make[128];
  char model[128];
  char software[128];

  // Capture settings (imgdata.other)
  char artist[64];
  char desc[512];
  long long timestamp;  // time_t
  float iso_speed;
  float shutter;
  float aperture;
  float focal_len;

  // Flash (imgdata.color)
  float flash_used;

  // Lens info (imgdata.lens)
  char lens_make[128];
  char lens_model[128];
  float min_focal;
  float max_focal;
  float max_ap_min_focal;
  float max_ap_max_focal;
};

struct LapLibRawDataErrorState {
  bool occurred;
};

void lap_libraw_data_error_callback(void *callback_data, const char *file,
                                    const long long offset) {
  (void)file;
  (void)offset;
  auto *state = static_cast<LapLibRawDataErrorState *>(callback_data);
  if (state) {
    state->occurred = true;
  }
}

void *lap_libraw_open_file(const char *utf8_path, int *err) {
  std::unique_ptr<LapCachedFileDatastream> stream;
  libraw_data_t *raw = nullptr;
  try {
    stream = std::make_unique<LapCachedFileDatastream>(utf8_path);
    if (!stream->valid()) {
      if (err) {
        *err = LIBRAW_IO_ERROR;
      }
      return nullptr;
    }

    raw = libraw_init(0);
    if (!raw) {
      if (err) {
        *err = -1;
      }
      return nullptr;
    }

    // Use camera white balance and matrix for processed preview rendering.
    // These parameters are consulted during file open for matrix-backed cameras
    // such as many Nikon NEF samples, so they must be set before open_datastream().
    raw->params.use_camera_wb = 1;
    raw->params.use_camera_matrix = 1;

    auto *cpp_raw = static_cast<LibRaw *>(raw->parent_class);
    int ret = cpp_raw ? cpp_raw->open_datastream(stream.get())
                      : LIBRAW_UNSPECIFIED_ERROR;
    if (ret != LIBRAW_SUCCESS) {
      if (err) {
        *err = ret;
      }
      libraw_close(raw);
      return nullptr;
    }

    auto *session = new LapRawSession();
    session->raw = raw;
    session->stream = std::move(stream);
    if (err) {
      *err = LIBRAW_SUCCESS;
    }
    return session;
  } catch (const std::bad_alloc &) {
    if (raw) {
      libraw_close(raw);
    }
    if (err) {
      *err = LIBRAW_UNSUFFICIENT_MEMORY;
    }
    return nullptr;
  } catch (...) {
    if (raw) {
      libraw_close(raw);
    }
    if (err) {
      *err = LIBRAW_UNSPECIFIED_ERROR;
    }
    return nullptr;
  }
}

void *lap_libraw_open_buffer(const unsigned char *data, size_t len, int *err) {
  libraw_data_t *raw = nullptr;
  try {
    raw = libraw_init(0);
    if (!raw) {
      if (err) {
        *err = -1;
      }
      return nullptr;
    }

    // Use camera white balance and matrix for processed preview rendering.
    // These parameters are consulted during file open for matrix-backed cameras
    // such as many Nikon NEF samples, so they must be set before open_buffer().
    raw->params.use_camera_wb = 1;
    raw->params.use_camera_matrix = 1;

    int ret = libraw_open_buffer(raw, data, len);
    if (ret != LIBRAW_SUCCESS) {
      if (err) {
        *err = ret;
      }
      libraw_close(raw);
      return nullptr;
    }

    auto *session = new LapRawSession();
    session->raw = raw;
    if (err) {
      *err = LIBRAW_SUCCESS;
    }
    return session;
  } catch (const std::bad_alloc &) {
    if (raw) {
      libraw_close(raw);
    }
    if (err) {
      *err = LIBRAW_UNSUFFICIENT_MEMORY;
    }
    return nullptr;
  } catch (...) {
    if (raw) {
      libraw_close(raw);
    }
    if (err) {
      *err = LIBRAW_UNSPECIFIED_ERROR;
    }
    return nullptr;
  }
}

void lap_libraw_close(void *handle) {
  try {
    auto *session = static_cast<LapRawSession *>(handle);
    if (session) {
      if (session->raw) {
        libraw_close(session->raw);
        session->raw = nullptr;
      }
      delete session;
    }
  } catch (...) {
  }
}

const char *lap_libraw_strerror(int code) { return libraw_strerror(code); }

int lap_libraw_get_dimensions(void *handle, unsigned int *width,
                              unsigned int *height, int *flip) {
  try {
    libraw_data_t *raw = unwrap_raw(handle);
    if (!raw) {
      return LIBRAW_UNSPECIFIED_ERROR;
    }

    int ret = libraw_adjust_sizes_info_only(raw);
    if (ret != LIBRAW_SUCCESS) {
      return ret;
    }

    if (width) {
      *width = static_cast<unsigned int>(raw->sizes.iwidth ? raw->sizes.iwidth
                                                           : raw->sizes.width);
    }
    if (height) {
      *height = static_cast<unsigned int>(raw->sizes.iheight ? raw->sizes.iheight
                                                             : raw->sizes.height);
    }
    if (flip) {
      *flip = raw->sizes.flip;
    }

    return LIBRAW_SUCCESS;
  } catch (const std::bad_alloc &) {
    return LIBRAW_UNSUFFICIENT_MEMORY;
  } catch (...) {
    return LIBRAW_UNSPECIFIED_ERROR;
  }
}

int lap_libraw_get_meta(void *handle, LapLibRawMeta *out) {
  try {
    libraw_data_t *raw = unwrap_raw(handle);
    if (!raw || !out) {
      return LIBRAW_UNSPECIFIED_ERROR;
    }

    std::memset(out, 0, sizeof(*out));

    // Camera info
    if (raw->idata.make[0]) {
      std::strncpy(out->make, raw->idata.make, sizeof(out->make) - 1);
    }
    if (raw->idata.model[0]) {
      std::strncpy(out->model, raw->idata.model, sizeof(out->model) - 1);
    }
    if (raw->idata.software[0]) {
      std::strncpy(out->software, raw->idata.software, sizeof(out->software) - 1);
    }

    // Capture settings
    if (raw->other.artist[0]) {
      std::strncpy(out->artist, raw->other.artist, sizeof(out->artist) - 1);
    }
    if (raw->other.desc[0]) {
      std::strncpy(out->desc, raw->other.desc, sizeof(out->desc) - 1);
    }
    out->timestamp = raw->other.timestamp;
    out->iso_speed = raw->other.iso_speed;
    out->shutter = raw->other.shutter;
    out->aperture = raw->other.aperture;
    out->focal_len = raw->other.focal_len;

    // Flash
    out->flash_used = raw->color.flash_used;

    // Lens info
    const auto &lens = raw->lens;
    if (lens.LensMake[0]) {
      std::strncpy(out->lens_make, lens.LensMake, sizeof(out->lens_make) - 1);
    }
    if (lens.Lens[0]) {
      std::strncpy(out->lens_model, lens.Lens, sizeof(out->lens_model) - 1);
    } else if (lens.makernotes.Lens[0]) {
      std::strncpy(out->lens_model, lens.makernotes.Lens, sizeof(out->lens_model) - 1);
    }
    out->min_focal = lens.makernotes.MinFocal;
    out->max_focal = lens.makernotes.MaxFocal;
    out->max_ap_min_focal = lens.makernotes.MaxAp4MinFocal;
    out->max_ap_max_focal = lens.makernotes.MaxAp4MaxFocal;

    return LIBRAW_SUCCESS;
  } catch (const std::bad_alloc &) {
    return LIBRAW_UNSUFFICIENT_MEMORY;
  } catch (...) {
    return LIBRAW_UNSPECIFIED_ERROR;
  }
}

int lap_libraw_get_thumbnail_count(void *handle) {
  libraw_data_t *raw = unwrap_raw(handle);
  if (!raw) {
    return 0;
  }
  return raw->thumbs_list.thumbcount;
}

int lap_libraw_get_thumbnail_info(void *handle, int index,
                                  LapLibRawThumbInfo *out) {
  libraw_data_t *raw = unwrap_raw(handle);
  if (!raw || !out || index < 0 || index >= raw->thumbs_list.thumbcount) {
    return LIBRAW_UNSPECIFIED_ERROR;
  }
  const auto &item = raw->thumbs_list.thumblist[index];
  out->is_jpeg = (item.tformat == LIBRAW_INTERNAL_THUMBNAIL_JPEG) ? 1 : 0;
  out->width = item.twidth;
  out->height = item.theight;
  out->len = item.tlength;
  out->flip =
      (item.tflip != 0xffff) ? static_cast<int>(item.tflip) : raw->sizes.flip;
  return LIBRAW_SUCCESS;
}

int lap_libraw_extract_thumbnail(void *handle, int index,
                                 LapLibRawImage *out) {
  try {
    libraw_data_t *raw = unwrap_raw(handle);
    if (!raw || !out) {
      return LIBRAW_UNSPECIFIED_ERROR;
    }

    std::memset(out, 0, sizeof(*out));

    int ret = index >= 0 ? libraw_unpack_thumb_ex(raw, index) : libraw_unpack_thumb(raw);
    if (ret != LIBRAW_SUCCESS) {
      return ret;
    }

    const auto &thumb = raw->thumbnail;
    out->format = static_cast<int>(thumb.tformat);
    out->width = thumb.twidth;
    out->height = thumb.theight;
    out->colors = static_cast<unsigned short>(thumb.tcolors);
    out->bits = thumb.tformat == LIBRAW_THUMBNAIL_BITMAP16 ? 16 : 8;
    out->len = thumb.tlength;
    out->flip = raw->sizes.flip;

    if (index >= 0 && index < raw->thumbs_list.thumbcount) {
      int tflip = raw->thumbs_list.thumblist[index].tflip;
      if (tflip != 0xffff) {
        out->flip = tflip;
      }
    }

    if (thumb.tlength > 0 && thumb.thumb) {
      out->data = static_cast<unsigned char *>(std::malloc(thumb.tlength));
      if (!out->data) {
        return LIBRAW_UNSUFFICIENT_MEMORY;
      }
      std::memcpy(out->data, thumb.thumb, thumb.tlength);
    }

    return LIBRAW_SUCCESS;
  } catch (const std::bad_alloc &) {
    return LIBRAW_UNSUFFICIENT_MEMORY;
  } catch (...) {
    return LIBRAW_UNSPECIFIED_ERROR;
  }
}

int lap_libraw_render_preview(void *handle, int half_size,
                              int strict_data_error, int auto_bright,
                              LapLibRawImage *out) {
  try {
    auto *session = static_cast<LapRawSession *>(handle);
    libraw_data_t *raw = session ? session->raw : nullptr;
    if (!raw || !out) {
      return LIBRAW_UNSPECIFIED_ERROR;
    }

    std::memset(out, 0, sizeof(*out));

    if (session->stream) {
      session->stream->prepare_for_unpack();
    }

    if (half_size) {
      raw->params.half_size = 1;
    }

    struct LapDataErrorHandlerGuard {
      libraw_data_t *raw;
      bool active;
      ~LapDataErrorHandlerGuard() {
        if (active && raw) {
          libraw_set_dataerror_handler(raw, nullptr, nullptr);
        }
      }
    };

    LapLibRawDataErrorState data_error = {false};
    LapDataErrorHandlerGuard data_error_guard = {raw, false};
    if (strict_data_error) {
      libraw_set_dataerror_handler(raw, lap_libraw_data_error_callback,
                                   &data_error);
      data_error_guard.active = true;
    }

    int ret = libraw_unpack(raw);
    if (strict_data_error && data_error.occurred) {
      return LIBRAW_IO_ERROR;
    }
    if (ret != LIBRAW_SUCCESS) {
      return ret;
    }

    raw->params.no_auto_bright = auto_bright ? 0 : 1;
    libraw_set_output_bps(raw, 8);

    ret = libraw_dcraw_process(raw);
    if (strict_data_error && data_error.occurred) {
      return LIBRAW_IO_ERROR;
    }
    if (ret != LIBRAW_SUCCESS) {
      return ret;
    }

    int err = LIBRAW_SUCCESS;
    libraw_processed_image_t *image = libraw_dcraw_make_mem_image(raw, &err);
    if (strict_data_error && data_error.occurred) {
      if (image) {
        libraw_dcraw_clear_mem(image);
      }
      return LIBRAW_IO_ERROR;
    }
    if (!image) {
      return err != LIBRAW_SUCCESS ? err : LIBRAW_UNSPECIFIED_ERROR;
    }

    out->format = static_cast<int>(image->type);
    out->width = image->width;
    out->height = image->height;
    out->colors = image->colors;
    out->bits = image->bits;
    out->len = image->data_size;
    out->flip = raw->sizes.flip;

    if (image->data_size > 0) {
      out->data = image->data;
      out->owner = image;
    } else {
      libraw_dcraw_clear_mem(image);
    }

    return LIBRAW_SUCCESS;
  } catch (const std::bad_alloc &) {
    return LIBRAW_UNSUFFICIENT_MEMORY;
  } catch (...) {
    return LIBRAW_UNSPECIFIED_ERROR;
  }
}

void lap_libraw_free_image(LapLibRawImage *img) {
  try {
    if (!img) {
      return;
    }
    if (img->owner) {
      libraw_dcraw_clear_mem(static_cast<libraw_processed_image_t *>(img->owner));
      img->owner = nullptr;
      img->data = nullptr;
    } else if (img->data) {
      std::free(img->data);
      img->data = nullptr;
    }
  } catch (...) {
  }
}

}
