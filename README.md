<div align="center">

<img src="docs/title.png" alt="mania2mp4" width="720">

**Turn osu!mania replays into mp4 videos!**

[Download](https://github.com/ketrewq/mania2mp4/releases/latest/download/mania2mp4-windows.zip) · [Technical](#technical) · [Todo](#todo) · [Contributing](#contributing)

[한국어 설치 방법](#설치-방법-한국어) | [English install guide](#install-english)

<img src="docs/screenshot.png" alt="mania2mp4 window" width="820">

<img src="docs/comparison.webp" alt="The same replay side by side: a screen recording of osu! on the left, the mania2mp4 video on the right" width="820">

*The same replay: recorded from osu! (left), rendered by mania2mp4 (right).* [▶ Watch with sound](docs/comparison.mp4)

</div>

## What is this?

mania2mp4 is a Windows app that converts an osu!mania replay (`.osr`) into an mp4 video, with your skin, the song and the score display.

- Supports **1K to 18K**.
- Finds beatmaps and skins in your osu! (stable) folder automatically.
- Everything runs on your PC.

## 설치 방법 (한국어)

1. [mania2mp4-windows.zip](https://github.com/ketrewq/mania2mp4/releases/latest/download/mania2mp4-windows.zip)을 다운로드합니다.
2. 압축을 풉니다. `mania2mp4.exe`와 `ffmpeg.exe`는 같은 폴더에 위치해야 합니다.
3. `mania2mp4.exe`를 실행하고 리플레이(`.osr`)를 창에 끌어다 놓습니다.
4. 비트맵과 스킨은 osu!(stable) 폴더에서 자동으로 찾습니다. `.osz`와 `.osk`를 직접 넣을 수 있습니다.
5. **render mp4**를 누르면 `동영상 폴더\mania2mp4` 폴더에 저장됩니다.

Windows 10/11 64비트용입니다.

- **"Windows의 PC 보호" 창이 뜨면** 추가 정보 → 실행을 누르세요. 서명되지 않은 앱이라서 나오는 안내입니다.
- **창이 열리지 않으면** [WebView2 런타임](https://developer.microsoft.com/microsoft-edge/webview2/)을 설치하세요.

## Install (English)

1. Download [mania2mp4-windows.zip](https://github.com/ketrewq/mania2mp4/releases/latest/download/mania2mp4-windows.zip).
2. Unzip it. Keep `mania2mp4.exe` and `ffmpeg.exe` in the same folder.
3. Run `mania2mp4.exe` and drop a replay (`.osr`) onto the window.
4. The beatmap and skins are found in your osu! (stable) folder. Without osu!, add the `.osz` and `.osk` yourself.
5. Press **render mp4**. The video is saved to `Videos\mania2mp4`.

For 64-bit Windows 10/11.

- **If "Windows protected your PC" appears**, choose More info → Run anyway. It shows up because the app is not signed.
- **If no window opens**, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Most PCs already have it.

## Technical

### Scoring and rendering

The goal is a video you can't tell apart from the replay played in-game. mania2mp4 replays every press against the beatmap and works out each judgement, combo, accuracy, score and health value again, following the rules of osu! stable. Every component of the gameplay is drawn from the skin the way the game draws it.

### Skins

Not every skin is fully compatible, but most are. The same moment in different skins:

<img src="docs/skins.png" alt="One moment of a 4K replay rendered in eight different skins" width="820">

Not drawn yet: combo-burst characters, the warning arrows before the first note, and the combo-break color. If your skin looks wrong, please [open an issue](https://github.com/ketrewq/mania2mp4/issues) with the skin's name.

### Building from source

See [backend/README.md](backend/README.md) (Korean). The renderer is written in Rust, the interface in Svelte.

## Todo

- [ ] Result screen at the end, with the score and rank
- [ ] osu!lazer version (lazer replays can already be opened, but have had little testing)
- [ ] Combo bursts, warning arrows and combo-break color
- [ ] Flashlight mod
- [ ] More testing with real 10K+ replays
- [ ] Rewrite with completely human written code

## Contributing

Issues and pull requests are welcome, in Korean or English.

> [!IMPORTANT]
> **I review everything myself, so replies can be slow.** Thank you for your patience. This project is heavily vibe-coded. I'm not going to steal your SSN or anything, but if you run into a problem, please open an issue!
>
> **이슈와 PR은 제가 직접 확인하기 때문에 답변이 조금 느릴 수 있습니다.** 개발에 LLM을 활용했습니다. 이슈와 PR이 개발에 도움이 됩니다.

Bug reports from many different setups help the most: other skins, key counts, mods, screen sizes and PCs. Please include the replay (`.osr`), the beatmap link, the skin name and a screenshot if you can.

다양한 환경에서 보내 주시는 버그 리포트가 큰 도움이 됩니다. 리플레이, 비트맵 링크, 스킨 이름, 스크린샷을 함께 올려 주세요.

## Credits

- Maria artwork drawn by [@ketrewq](https://github.com/ketrewq).
- Skins shown above belong to their creators and are not included in the download.
- The download includes [FFmpeg](https://ffmpeg.org) with [x264](https://www.videolan.org/developers/x264.html), a separate program under the GPL. Its source is attached to every release as `ffmpeg-source.tar`.
- Not affiliated with osu! or ppy.

## License

The code is under the [MIT License](LICENSE).
