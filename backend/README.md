# mania2mp4

osu!mania 리플레이(`.osr`)를 mp4로 렌더한다. 한 크레이트에서 실행 파일 두 개가 나온다.

- `mania2mp4.exe`: Windows 앱. 인자 없이 실행하면 창이 열리고, 인자를 주면 명령줄로 렌더한다.
- `mania2mp4-server.exe`: 기존 웹사이트용 백엔드.

## Windows 앱

릴리스에는 `dist\release` 의 `mania2mp4-windows.zip` 과 `ffmpeg-source.tar` 를 **둘 다, 이름 그대로** 올린다.
ffmpeg은 GPL이라 소스가 같이 있어야 하고, 이름이 같아야 README의 최신 버전 링크가 계속 동작한다.

```pwsh
# app 폴더에서
.\ffmpeg\build.ps1   # 처음 한 번 (Docker 필요): 배포용 ffmpeg.exe와 소스 묶음
.\package.ps1        # ..\dist\mania2mp4 (앱), ..\dist\release (릴리스에 올릴 파일)
```

영상은 `동영상\mania2mp4` 에 저장되고 기존 파일을 덮어쓰지 않는다.

```pwsh
mania2mp4.exe --osr replay.osr [--osz map.osz] [--osk skin.osk | --skin "설치된 스킨 이름"] [-o out.mp4]
```

### osu! (stable) 연동 — `src/osu_install.rs`
- 설치 위치는 `OSU_DIR`, 레지스트리, `%LOCALAPPDATA%\osu!` 순서로 찾고 읽기만 한다.
- 스킨: `Skins` 폴더 목록이 드롭다운에 나오고 osu!에서 쓰는 스킨이 기본값이다.
- 비트맵: `.osz` 를 안 주면 리플레이의 해시로 `osu!.db` 를 찾아 `Songs` 폴더에서 읽는다.
- 비트맵 칸을 누르면 리플레이의 맵 폴더(없으면 `Songs`)에서 창이 열린다. `.osu` 를 고르면 그 폴더 전체를 쓴다.
- 설정 파일(`osu!.<사용자>.cfg`)에는 로그인 정보도 있으므로 필요한 키만 읽는다.

## 리플레이 재현
- `.osr` 에는 키 입력과 최종 합계만 있어서 판정은 전부 다시 계산한다 (`src/render/simulate.rs`).
  stable(ScoreV1)은 롱노트를 한 번, lazer/ScoreV2는 머리와 꼬리를 따로 판정한다.
- 화면에 나오는 최종 합계는 리플레이에 기록된 값에 맞춘다.
- 점검: `cargo run --release --example check_replays` 가 설치된 osu!의 모든 매니아 리플레이로
  계산한 판정 수와 기록을 비교한다. 규칙을 바꿨다면 이 숫자가 나빠지지 않는지 볼 것.
- 모드: DT/NC/HT, EZ/HR, HD/FI, MR, RD, 키 수 모드, lazer의 배속/DA/HO/IN/CS.
- 키 수는 1K~18K. 스킨에 그 키 수가 없으면 가장 가까운 레이아웃을, 스킨이 없으면 내장 테마를 쓴다.

## 웹 서버
```pwsh
$env:CARGO_TARGET_DIR = "C:\m2m-target"   # OneDrive 경로 빌드 회피
$env:FFMPEG_PATH = "C:\path\to\ffmpeg.exe"
$env:PORT = "8788"
cargo run --release --bin mania2mp4-server
```
- `GET /healthz`
- `POST /v1/prepare` (multipart `osr`, `osz`, 선택 `osk`): 파싱 결과 JSON
- `POST /v1/render?width=&height=&fps=&scrollSpeed=&startTimeMs=&endTimeMs=`: `video/mp4`

## 아직 안 된 것
- osu!standard 맵을 매니아로 변환한 플레이 (오류로 안내).
- Flashlight, 배속이 도중에 변하는 모드 (경고로 안내).
- stable 롱노트의 콤보 틱: 플레이 중간 콤보가 실제보다 낮게 보일 수 있다.
