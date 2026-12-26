# Builds the ffmpeg.exe that ships with mania2mp4: only what the app uses.
# The two source archives are the exact ones attached to the GitHub release.
#   .\ffmpeg\build.ps1
FROM debian:trixie-slim AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc-mingw-w64-x86-64-win32 binutils-mingw-w64-x86-64 gcc libc6-dev \
    make nasm pkg-config bzip2 xz-utils perl diffutils

WORKDIR /src
COPY src/ /src/
COPY SHA256SUMS /src/
RUN sha256sum -c SHA256SUMS && for f in *.tar.*; do tar xf "$f"; done

RUN cd x264-*/ && ./configure --host=x86_64-w64-mingw32 --cross-prefix=x86_64-w64-mingw32- \
      --prefix=/opt/m2m --enable-static --disable-cli --disable-opencl --disable-avs \
      --bit-depth=8 \
    && make -j8 install

RUN cd ffmpeg-*/ && PKG_CONFIG_LIBDIR=/opt/m2m/lib/pkgconfig ./configure \
      --arch=x86_64 --target-os=mingw32 --cross-prefix=x86_64-w64-mingw32- \
      --pkg-config=pkg-config --pkg-config-flags=--static \
      --extra-ldflags=-static --extra-version=mania2mp4 \
      --disable-everything --disable-autodetect --disable-network --disable-debug --disable-doc \
      --disable-ffplay --disable-ffprobe --disable-avdevice \
      --enable-w32threads --enable-gpl --enable-libx264 \
      --enable-protocol=file,pipe,fd \
      --enable-demuxer=rawvideo,mp3,ogg,wav,w64,flac,aac,mov,asf,aiff \
      --enable-parser=mpegaudio,vorbis,opus,flac,aac \
      --enable-decoder=rawvideo,mp3float,mp2float,vorbis,opus,flac,aac,alac,wmav1,wmav2,adpcm_ms,adpcm_ima_wav,pcm_alaw,pcm_mulaw,pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le \
      --enable-encoder=libx264,aac --enable-muxer=mp4 \
      --enable-filter=aresample,asetrate,atempo,apad,aformat,anull,atrim,scale,format,null,trim \
    && make -j8 ffmpeg.exe && x86_64-w64-mingw32-strip ffmpeg.exe \
    && x86_64-w64-mingw32-objdump -p ffmpeg.exe | grep 'DLL Name' \
    && mkdir /out && cp ffmpeg.exe /out/ && cp COPYING.GPLv2 /out/LICENSE-ffmpeg-GPLv2.txt

FROM scratch
COPY --from=build /out/ /
