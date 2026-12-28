<div align="center">
  <img src="../docs/public/icon.png" alt="Lap Logosu" width="120" style="border-radius: 20px">
  <h1>Lap - Gizli Yerel Fotoğraf Yöneticisi</h1>
  <h3>macOS, Windows ve Linux için açık kaynaklı masaüstü fotoğraf yöneticisi.</h3>
  <p>
    <a href="https://trendshift.io/repositories/24497?utm_source=repository-badge&amp;utm_medium=badge&amp;utm_campaign=badge-repository-24497" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/repositories/24497" alt="julyx10%2Flap | Trendshift" width="250" height="55"/></a>
  </p>
  <p>
    <a href="https://github.com/julyx10/lap/releases"><img src="https://img.shields.io/github/v/release/julyx10/lap" alt="GitHub sürümü"></a>
    <a href="https://github.com/julyx10/lap/releases"><img src="https://img.shields.io/github/downloads/julyx10/lap/total" alt="GitHub toplam indirme"></a>
    <a href="https://github.com/julyx10/lap/stargazers"><img src="https://img.shields.io/github/stars/julyx10/lap" alt="GitHub yıldızları"></a>
  </p>
</div>

[English](../README.md) | [Česky](README.cs.md) | [Deutsch](README.de.md) | [Español](README.es.md) | [Français](README.fr.md) | [Italiano](README.it.md) | [Magyar](README.hu.md) | [Nederlands](README.nl.md) | [Polski](README.pl.md) | [Português](README.pt.md) | Türkçe | [Русский](README.ru.md) | [Українська](README.uk.md) | [Tiếng Việt](README.vi.md) | [中文简体](README.zh-CN.md) | [中文繁體](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)

Lap; macOS, Windows ve Linux için ücretsiz, açık kaynaklı ve yerel öncelikli bir fotoğraf yöneticisidir. Mevcut fotoğraf klasörlerinize göz atın ve düzenleyin, cihaz üzerinde yapay zekayla arama yapın ve büyük kitaplıkları bulut hesabı veya abonelik olmadan yönetin.

<div align="center">
  <p><strong><a href="https://julyx10.github.io/lap/">RESMİ WEB SİTESİ</a> | <a href="https://julyx10.github.io/lap/demos/lap/index.html">DEMO</a></strong></p>
</div>

> [!IMPORTANT]
> Lap'in şu anki tek resmî web sitesi [julyx10.github.io/lap](https://julyx10.github.io/lap/) adresidir.
> `lapphotos.com` resmî bir web sitesi değildir, Lap projesiyle hiçbir ilişkisi yoktur ve proje tarafından yetkilendirilmemiş veya onaylanmamıştır.

## Lap'i İndirin

Mümkün olduğunca Lap'i üçüncü taraf web siteleri yerine doğrudan [GitHub Releases](https://github.com/julyx10/lap/releases) sayfasından indirin.


| Platform | Paket | Not |
| :-- | :-- | :-- |
| **macOS (Apple Silicon / Intel)** | `_aarch64.dmg` / `_x64.dmg` | Apple tarafından noter onaylı |
| **Windows 10/11 (x64 / ARM64)** | `_x64_en-US.msi` / `_arm64_en-US.msi` | İmzasız. Tarayıcınız indirmeyi engellerse **Yine de sakla** seçeneğini seçin. SmartScreen yükleyiciyi engellerse **Daha fazla bilgi** → **Yine de çalıştır** seçeneğini seçin. |
| **Linux (x64 / ARM64)** | `_amd64.deb` / `_arm64.deb` | Debian tabanlı dağıtımlar için (Ubuntu, Debian, Linux Mint vb.) |
| **Linux (x64 / ARM64)** | `_amd64.AppImage` / `_aarch64.AppImage` | Dosyayı çalıştırılabilir yapın, ardından çift tıklayarak çalıştırın |

### Homebrew ile macOS

```bash
brew install --cask lap
```

Daha önce `julyx10/lap` tap'i ile mi kurdunuz? [Geçiş talimatlarına](https://github.com/julyx10/lap/discussions/567) bakın.

## Ekran Görüntüleri

<p align="center">
  <img src="../docs/public/screenshots/lap_library.png" alt="Lap yerel fotoğraf kitaplığı yöneticisi" width="900">
  <img src="../docs/public/screenshots/lap_map_view.png" alt="Lap harita görünümü" width="900">
  <img src="../docs/public/screenshots/lap_compare.png" alt="Lap'te histogramlarla fotoğraf karşılaştırması" width="900">
  <img src="../docs/public/screenshots/lap_people.png" alt="Lap'te yüz tanıma ve yaş gösterimi" width="900">
</p>

## Neden Lap

- **Gizli, cihaz üzerinde yapay zeka.** Açıklamayla arama yapın, benzer fotoğrafları bulun ve yüze göre göz atın; tüm işlemler yerel olarak gerçekleştirilir.
- **Klasörleriniz, sizin kontrolünüzde.** Mevcut klasörleri doğrudan açın. Özgün dosyalarınız yerinde kalır; yükleme veya kitaplık içe aktarma zorunluluğu yoktur.
- **Uygulamalar arasında çalışan meta veriler.** Gömülü EXIF/IPTC/XMP ve mevcut sidecar dosyalarını okur; düzenlenen meta verileri özgün dosyalara dokunmadan XMP sidecar dosyalarına kaydetme desteği sunar.
- **Fotoğrafçılar için tasarlanmış eleme.** Boşluk tuşuyla anında önizleme, derecelendirme sonrası otomatik ilerleme, otomatik odak alanı katmanı, dört bölmeli karşılaştırma ve yinelenen saklama kuralları.
- **100.000'den fazla fotoğraf ve video içeren kitaplıklar için üretildi.** Yerel bir Rust çekirdeği göz atma, arama ve taramayı güçlendirir.
- **Ücretsiz ve açık kaynak.** Abonelik yok, hesap yok, zorunlu ekosistem yok. macOS, Windows ve Linux'ta 19 dil.

## Özellikler

- **Esnek kitaplık gezintisi**: tarih, son eklenenler, klasör, konum, kamera, lens, etiketler, derecelendirmeler ve yüzlere göre; sıralama, filtreler ve arama ile.
- **Klasör öncelikli iş akışı**: birden fazla kitaplık, isteğe bağlı klasör dizinleme, albümü yeniden bağlama, sürükle-bırak ve kopyala-yapıştır içe/dışa aktarma, toplu yeniden adlandırma, dosya sistemi eşitleme ve güvenli taşı/kopyala/sil işlemleri.
- **Yerel yapay zeka araması**: metin istemleri, görsel benzerlik, konular, yüz kümeleme ve 50'den fazla dilde isteğe bağlı çok dilli arama.
- **Meta veri düzenleme ve XMP eşitleme**: gömülü EXIF/IPTC/XMP ve sidecar dosyalarını okuyun; metin alanlarını, çekim tarihlerini, GPS ve IPTC konumlarını düzenleyin ve **Meta Verileri XMP'ye Kaydet / XMP'den Oku** ya da isteğe bağlı otomatik XMP geri yazma ile eşitleyin.
- **Akıllı Albümler**: özel gruplandırma, sıralama, klasör adı filtreleri ve aranabilir değer seçicilerle kural tabanlı görünümleri kaydeder.
- **Tarihe göre düzenlenmiş içe aktarma**: gün, ay, yıl veya tek klasör düzenleri, özgün dosya adları ve yinelenen atlama ile.
- **Koleksiyonlar ve hiyerarşik etiketler**: dosyaları toplu olarak düzenlemek için; sürükleyerek yeniden sıralanabilen etiket ağacı ve alt ağaç sayıları ile.
- **Yinelenen temizliği**: saklama kuralları (tercih edilen klasörler, biçim, boyut, tarih), isteğe bağlı JPEG meta verilerini yoksayarak eşleştirme, geri kazanılabilir alan özetleri ve toplu kaldırma ile.
- **Eleme ve karşılaştırma araçları**: histogramlı dört bölmeli karşılaştırma görüntüleyici ve otomatik ilerleme dahil.
- **Yerleşik düzenleme**: kırpma, istenen açıyla düzeltme, döndürme, çevirme, yeniden boyutlandırma ve temel fotoğraf ayarlamaları.
- **Fotoğraf Kolajı**: seçili fotoğrafları ızgara, hizalı mozaik veya serbest yığın düzenlerinde bir araya getirin.
- **Apple Live Photos ve Google Motion Photos**: hareketli oynatma ve birleşik Akıllı Albüm filtresi ile.
- **RAW + JPEG/HEIC çiftleri**: tek öğe olarak görüntülenir ve dosya işlemleri sırasında bir arada tutulur; silme kapsamı seçeneği ile.
- **Yapılandırılabilir RAW küçük resimleri ve önizlemeleri**: RAW işleme veya kameranın gömülü önizlemesi kullanılarak; ayarlanabilir parlaklık ve RAW+JPEG çift görünümü ile.
- **Özelleştirilebilir Dosya Bilgisi**: seçilebilir alanlar, Kamera Ayarları MakerNotes, gerektiğinde yüklenen ayrıntılar ve görüntüleyicide otomatik odak alanı katmanı ile.
- **İnteraktif Harita Görünümü**: coğrafi konum etiketli fotoğraf ve videoları, geçerli filtrelerinizi izleyen kümeler halinde keşfedin.
- **Çevrimdışı albüm gezintisi**: bağlantısı kesilen veya ağ depolamasındaki albümleri önbelleğe alınmış küçük resimlerle görünür tutar.
- **Yalnızca bulutta dosya gezintisi**: OneDrive İsteğe Bağlı Dosyalar ve macOS verisiz dosyaları için: indirmeden dizine eklenir ve gösterilir. Lap bunları asla otomatik olarak indirmez.
- **Özelleştirilebilir açık ve koyu temalar**: isteğe bağlı olarak sistem görünümünü izler.
- **Geniş biçim desteği**: 60'tan fazla fotoğraf, RAW ve video biçimi, ayrıca Affinity belge önizlemeleri.

## Meta Veriler ve Veri Sahipliği

Lap klasör önceliklidir. Lap'te gösterilen bilgilerin çoğu dosyalarınızdan okunur ve organizasyonunuzu standart XMP sidecar dosyalarına geri yazmayı seçebilirsiniz; böylece dosyalarla birlikte taşınır ve diğer fotoğraf uygulamaları tarafından okunabilir kalır.

Lap; Lightroom, digiKam, darktable ve ACDSee'den uyumlu meta verileri içe aktarır. Desteklenen alanlar uygulamaya göre değişir.

### Mevcut meta verileri okuma

- Özgün fotoğraflarınız ve videolarınız her zaman mevcut klasörlerinde sıradan dosyalar olarak kalır.
- Lap dosyayı dizine eklerken gömülü EXIF, IPTC ve XMP meta verileri okunur: çekim tarihi, kamera, lens, GPS, yönelim, derecelendirmeler, favoriler, anahtar kelimeler, eleme işaretleri, açıklamalar, başlık, manşet, oluşturan, telif hakkı. Organizasyon alanlarını yerel veritabanına aktarmak için **Ayarlar → Meta Veriler → Meta verileri içe aktar** seçeneğini açın; yerel düzenlemeleriniz korunur.
- Lap bir XMP sidecar dosyasından meta veri içe aktardığında, desteklenen sidecar değerleri GPS ve çekim tarihleri dahil gömülü değerlerin önüne geçer.

### Desteklenen düzenlemeleri XMP'ye kaydetme

- Başlık, manşet, açıklama, oluşturan, telif hakkı, çekim tarihi, GPS koordinatları ve IPTC konum alanları Lap'te düzenlenebilir. Düzenlemeler yerel veritabanına kaydedilir.
- **Meta Verileri XMP'ye Kaydet** (veya **Ayarlar → Meta Veriler** altında isteğe bağlı otomatik XMP geri yazma); etiketleri, derecelendirmeleri, favorileri, eleme durumlarını, düzenlenebilir metin alanlarını, çekim tarihlerini, GPS ve IPTC konumlarını sidecar dosyalarına yazar, ilgisiz XMP özelliklerini korur ve özgün dosyalara dokunmaz. **Meta Verileri XMP'den Oku** desteklenen alanları gerektiğinde sidecar dosyalarından yeniden yükler.
- Lap **içinde** dosyaları yeniden adlandırdığınızda, taşıdığınızda, kopyaladığınızda, sildiğinizde veya içe aktardığınızda, Lap yerel veritabanını günceller ve XMP sidecar dosyalarını ve desteklenen gruplanmış bileşenleri — Apple Live Photo parçaları, AAE sidecar dosyaları ve etkin RAW + JPEG/HEIC çiftleri — dosyalarla birlikte tutar. Bir RAW çiftini silerken dosyalardan birini veya ikisini birden silebilirsiniz. Birini saklarsanız ortak XMP sidecar dosyası kalan dosyayla kalır.
- Yerleşik bir fotoğraf düzenlemesini kaydetmek, elde edilen fotoğrafı seçilen hedefe yazar.

### Lap'in veritabanında kalanlar

Aşağıdakiler Lap kitaplık verileridir. Lap'in yerel veritabanında veya kitaplık yapılandırmasında saklanırlar:

- Koleksiyonlar, Akıllı Albümler ve kuralları, gruplandırma, sıralama ve düzenleme
- Yapay zeka arama verileri, yüz verileri, küçük resimler ve diğer dizin/önbellek verileri
- Etiketler, derecelendirmeler, favoriler, eleme durumları (seçilenler ve reddedilenler) ve düzenlenebilir meta veri alanları yerel veritabanında saklanır ve yukarıda açıklandığı gibi XMP'ye yazılabilir.

Desteklenen alanlar için **Meta Verileri XMP'ye Kaydet** seçeneğini seçene kadar (veya otomatik XMP geri yazmayı etkinleştirene kadar) düzenlemeler Lap'in veritabanında kalır. Koleksiyonlar, Akıllı Albümler, yapay zeka arama verileri ve yüz verileri Lap'e özel kalır ve XMP sidecar dosyalarına dahil edilmez. Bu organizasyonu korumak için veritabanınızı yedekleyin; yalnızca özgün dosyalarınızı kopyalamak onu korumaz.

### Lap dışında dosyalarla çalışma

Lap klasörleri yeniden tarayabilir ve birçok dosya sistemi değişikliğini algılayabilir. Meta veri içe aktarma etkinken XMP sidecar dosyalarındaki değişiklikleri de kontrol eder. Ancak Lap dışında yapılan değişiklikler — dosyaları yeniden adlandırma, taşıma, değiştirme veya kopyalama gibi — yalnızca Lap'te saklanan organizasyonu bozabilir.

Verilerini yerel veritabanında korumak için dosyaları Lap içinde yeniden adlandırın ve taşıyın; buna koleksiyon üyeliği de dahildir. Harici bir klasör veya sürücü taşınırsa katalog verilerini korumak için albümü Lap içinde yeniden bağlayabilirsiniz. Desteklenen meta verileri diğer uygulamalarla paylaşmak için **Meta Verileri XMP'ye Kaydet** seçeneğini kullanın (veya otomatik XMP geri yazmayı etkinleştirin) ve sidecar dosyasını dosyayla birlikte tutun. Dosyaları Lap dışında da yönetiyorsanız, Lap'in veritabanını ve yapılandırmasını fotoğraflarınızla birlikte yedekleyin. Veritabanı konumunu yönetebilir ve **Ayarlar → Gelişmiş** bölümünde yedek oluşturabilirsiniz.

Lap'in veritabanını veya yapılandırmasını silmek bu yerel organizasyon ve dizin verilerini kaldırır, ancak özgün medya dosyalarınızı silmez.

## Lap'i Kaldırma

Lap doğrudan mevcut fotoğraf klasörlerinizle çalışır. Lap'i kaldırmak veya veritabanı ve önbellek dosyalarını silmek özgün fotoğraflarınızı **silmez**.

Standart kaldırma adımları uygulamayı kaldırır. Lap'i tamamen kaldırmak için önce Lap'ten çıkın, uygulamayı kaldırın, ardından platformunuza uygun temizleme komutunu kullanarak yerel veritabanını, küçük resim önbelleğini ve yapılandırma dosyalarını silin.

### macOS

Lap'i Homebrew ile kurduysanız:

```bash
brew uninstall --cask lap
```

Elle kurulum için Lap'ten çıkın ve `Lap.app` dosyasını `Applications` klasöründen Çöp Sepeti'ne taşıyın.

Tüm Lap veritabanı, önbellek ve yapılandırma dosyalarını kaldırmak için:

```bash
rm -rf "$HOME/Library/Application Support/com.julyx10.lap" \
       "$HOME/Library/Caches/com.julyx10.lap" \
       "$HOME/Library/WebKit/com.julyx10.lap"
rm -f "$HOME/Library/Preferences/com.julyx10.lap.plist"
```

### Windows

**Ayarlar > Uygulamalar > Yüklü uygulamalar** bölümünü açın, **Lap**'i bulun ve **Kaldır**'ı seçin.

Ardından PowerShell'i açın ve tüm Lap veritabanı, önbellek ve yapılandırma dosyalarını kaldırın:

```powershell
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:LOCALAPPDATA\com.julyx10.lap"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:APPDATA\com.julyx10.lap"
```

### Linux

DEB kurulumları için paketi kaldırın:

```bash
sudo apt remove lap
```

Yerel olarak kurulmuş bir Arch paketi için `sudo pacman -R lap` kullanın.

AppImage kurulumları için Lap'ten çıkın ve indirilen `.AppImage` dosyasını silin.

Ardından tüm Lap veritabanı, önbellek ve yapılandırma dosyalarını kaldırın:

```bash
rm -rf "$HOME/.local/share/com.julyx10.lap" \
       "$HOME/.cache/com.julyx10.lap" \
       "$HOME/.config/com.julyx10.lap"
```

Lap ayarlarında özel bir veritabanı depolama dizini seçtiyseniz, yalnızca Lap veritabanı dosyaları içerdiğini doğruladıktan sonra o dizini ayrıca silin.

## Kaynaktan Derleme

Gereksinimler: Node.js 20+, pnpm, Rust stable.

```bash
# macOS sistem bağımlılıkları
xcode-select --install
brew install nasm pkg-config autoconf automake libtool cmake

# Linux sistem bağımlılıkları
# sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev \
#   patchelf nasm clang pkg-config autoconf automake libtool cmake

# Klonla ve derle
git clone --recursive https://github.com/julyx10/lap.git
cd lap
git submodule update --init --recursive
cargo install tauri-cli --version "^2.0.0" --locked
./scripts/download_models.sh            # Windows: .\scripts\download_models.ps1
./scripts/download_ffmpeg_sidecar.sh    # Windows: .\scripts\download_ffmpeg_sidecar.ps1
cd src-vite && pnpm install && cd ..
cargo tauri dev
```

Dağıtım paketleri, birlikte gelen libheif ve libde265 yerine sistem libheif'ine (1.17 veya daha yeni) bağlanabilir. Derleme için `LAP_SYSTEM_LIBHEIF=1` ayarlayın. Bu durumda `third_party/libheif` ve `third_party/libde265` alt modülleri gerekmez. HEVC kod çözme, sistem libheif'inin codec eklentilerine bağlıdır.

### Arch Linux (x86_64)

Deneysel kaynaktan derlenen Arch tarifi [`contrib/aur`](../contrib/aur/README.md) içindedir. Henüz AUR'da yayınlanmadı, bu nedenle `yay -S lap` henüz kullanılamıyor. Arch Linux'ta yerel olarak derlemek ve kurmak için:

```bash
cd contrib/aur
makepkg -s
sudo pacman -U lap-<version>-x86_64.pkg.tar.zst
```

Tarif, bir üst kaynak commit'ini sabitler ve birlikte gelen yapay zeka modellerinin ve FFmpeg araçlarının sağlama toplamlarını doğrular. Arch derlemesi, pacman'in güncellemelerden sorumlu kalması için uygulama içi otomatik güncellemeleri devre dışı bırakır; diğer platform derlemeleri mevcut güncelleyicilerini korur. Derleme ayrıntıları ve bekleyen sürüm kontrolleri için tarif kılavuzuna bakın.

## Desteklenen Biçimler

Lap 60'tan fazla fotoğraf, RAW ve video biçimini destekler.

| Tür | Biçimler |
| :--- | :--- |
| Fotoğraflar | JPG/JPEG/JFIF, PNG, GIF, BMP, TIFF, WebP, HEIC/HEIF/HIF, AVIF, JXL, PSD, EXR, HDR/RGBE, TGA, JPEG 2000 (JP2/J2K/J2C/JPC/JPF/JPX), DDS, DPX, QOI |
| RAW fotoğraflar | CR2, CR3, CRW, NEF, NRW, ARW, SRF, SR2, RAF, RW2, ORF, PEF, DNG, SRW, RWL, MRW, 3FR, MOS, IIQ, DCR, KDC, ERF, MEF, RAW, MDC |
| Affinity belgeleri | AF, AFPHOTO, AFDESIGN, AFPUB (gömülü önizleme) |
| Videolar | MP4, MOV, M4V, MKV, AVI, FLV, TS/MTS/M2TS, WMV, WebM, 3GP, MPG/MPEG, VOB, MOD/TOD, HEVC, ASF. H.264 oynatma tüm platformlarda desteklenir ve yerel oynatma kullanılamadığında otomatik uyumluluk işlemesi yapılır. HEVC/H.265 ve VP9, macOS'ta yerel olarak desteklenir. |

### Linux'ta Video Oynatma

Videolar oynatılmıyorsa GStreamer eklentilerini kurun:

```bash
sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-good
```

## Mimari

- Çekirdek: Tauri + Rust
- Ön yüz: Vue + Vite + Tailwind CSS
- Veri: SQLite

### Temel Kütüphaneler

| Kütüphane | Amaç |
| :-- | :-- |
| [LibRaw](https://github.com/LibRaw/LibRaw) | RAW fotoğraf kod çözme ve küçük resim çıkarma |
| [libheif](https://github.com/strukturag/libheif) | HEIC/HEIF/HIF fotoğraf kod çözme ve önizleme oluşturma |
| [libjpeg-turbo](https://libjpeg-turbo.org/) | Hızlı JPEG kod çözme ve küçük resim oluşturma |
| [FFmpeg](https://ffmpeg.org/) | Video işleme ve küçük resim oluşturma |
| [exiftool-rs](https://github.com/Le-Syl21/exiftool-rs) | ExifTool'un Rust portu |
| [Video.js](https://videojs.com/) | Platformlar arası video oynatma arayüzü |
| [ONNX Runtime](https://onnxruntime.ai/) | Yerel yapay zeka modeli çıkarım motoru |
| [CLIP](https://github.com/openai/CLIP) | Fotoğraf-metin benzerlik araması |
| [InsightFace](https://github.com/deepinsight/insightface) | Yüz algılama ve tanıma |
| [Leaflet](https://leafletjs.com/) | Coğrafi konum etiketli fotoğraflar için interaktif harita |
| [daisyUI](https://daisyui.com/) | Arayüz bileşen kütüphanesi |

## Lisans

GPL-3.0-or-later. [LICENSE](../LICENSE) dosyasına bakın.

## Gizlilik

Veri işleme ve isteğe bağlı çevrimiçi hizmetler hakkında ayrıntılar için [Gizlilik Politikasını](../PRIVACY.md) okuyun.
