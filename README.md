![print-fit demo: presets, then dragging the hole rim until the pin slides in](docs/demo.gif)

# print-fit

**“이 구멍과 이 핀을 모델링했는데, 내 프린터·내 재료로 뽑으면 들어갈까?”**

3D 프린팅 끼워맞춤 계산기입니다. 프린터 베드 위에 지금 숫자로 만든 두 부품을 3D로 보여 주고,
핀을 구멍에 끼워 보는 애니메이션과 함께 **쏙 끼워짐 / 빡빡함 / 안 들어감 / 헐거움** 중 하나로 답합니다.
Rust → WebAssembly 정적 웹앱이며 **100% 브라우저 안에서만** 동작합니다
(추적·분석 없음, 서버 없음, 실행 중 외부 네트워크 요청 없음, 외부 폰트·라이브러리 없음).

> **정직한 안내:** 모든 값은 **출발점**입니다. 재료 값과 보정값은 일반적인 근사치일 뿐이니,
> 중요한 부품은 반드시 **테스트 쿠폰**(보정·쿠폰 탭)을 출력해서 본인의 프린터와 재료로 확인하세요.

[English below](#english)

![3D print bed scene](docs/scene.png)

## 한국어

### 한 화면 구성
- **데스크톱:** 왼쪽은 WebGL2 3D 프린터 베드(텍스처 PEI 판, 격자, 베드 가장자리, 뒤쪽 갠트리·노즐)와
  떠 있는 판정 카드, 오른쪽은 탭 패널(**부품 / 계산기 / 보정·쿠폰 / 비교**).
- **모바일:** 위는 장면, 아래는 끌어서 크기를 바꾸는 바텀 시트(같은 탭).
- 페이지 자체는 스크롤되지 않습니다(1280×720, 1920×1080, 390×844, 844×390). 패널 내용만 스크롤됩니다.
- WebGL2를 쓸 수 없으면 2D 단면(간극 과장)으로 대신 보여 주고, 같은 드래그 핸들을 씁니다.

### 장면
- 구멍이 뚫린 블록과 핀(또는 사각 탭)을 **현재 숫자의 출력 예상 크기**로 코드에서 생성합니다.
  레이어 선(프린터별 레이어 높이), 첫 레이어 코끼리발 퍼짐, 가로 구멍의 천장 처짐이 실제로 보입니다.
  기성품은 금속(쇠축·베어링)·황동(인서트)으로 그립니다.
- **끼워보기:** 핀이 베드에서 들려 뒤집힌 뒤 구멍으로 들어갑니다.
  쏙 끼워짐 = 끝까지 들어가고 입구에 초록 링, 빡빡함 = 느려지다 바닥 근처에서 멈추고 주황 압력 링
  (“힘주면 들어감”), 안 들어감 = 입구에서 멈추고 원인 링(구멍·핀·코끼리발)에 빨간 링,
  헐거움 = 쑥 들어가서 간극에 비례해 흔들립니다. 설정이 바뀌면 자동으로 다시 재생되고,
  `prefers-reduced-motion`이면 애니메이션 없이 최종 상태만 보여 줍니다.
- **확대 단면:** 관절을 지나는 단면에서 간극을 ×20(구멍이 닫힐 정도면 그보다 작게) 과장하고 mm로 표시합니다.
- 궤도 회전·이동·확대(마우스·터치, 관성), 더블클릭 초기화, 시점 프리셋(원근/위/옆/단면),
  마우스를 올리면 부품 강조, 부품에 붙은 라벨(CAD 크기 → 출력 크기).
- **직접 조작:** 핀 끝의 청록 점을 바깥/안쪽으로 끌면 핀 CAD 크기가 0.05 mm씩, 구멍 테두리의 주황 점을
  끌면 구멍 CAD 크기가 바뀝니다. 입력값과 판정이 즉시 갱신되고, 되돌리기/다시 실행
  (Ctrl+Z / Ctrl+Shift+Z, 버튼)을 지원합니다.

### 부품 탭 (팔레트)
프린터(FDM 0.4, FDM 0.6, 레진 MSLA), 재료(PLA, PETG, ABS/ASA, TPU, 표준 레진),
결합 형태(둥근 핀+구멍, 사각 탭+슬롯, 기성품 쇠축 + 출력 구멍, 기성품 베어링 + 출력 축, M3 열압입 인서트 구멍),
구멍 방향(세로/가로), 용도(압입/고정, 빡빡함, 슬라이드, 회전), 첫 레이어 코끼리발 보정 켬/끔, 치수 입력.
칩을 누르면 장면의 부품이 고스트/스냅 애니메이션과 함께 바뀝니다.

**예시 구성** (각각 테스트로 판정을 확인합니다):
`5 mm 핀 · PLA FDM 0.4 · 간극 0.2 (쏙 끼워짐)`, `5 mm 핀 · 같은 치수 그대로 모델링 (안 들어감)`,
`608 베어링 축 · PETG · 간극 0.1 (빡빡함)`, `M3 인서트 구멍 · 레진 · 너무 큼 (헐거움)`,
`5 mm 핀 · 코끼리발 보정 끔 (안 들어감)`, `5 mm 핀 · 구멍을 가로로 출력 (빡빡함)`.
여기서 “간극”은 출력 후 예상 직경 간극입니다.

### 판정 모델 (`fit_core::setup`)
- 출력 크기: 기존 프로파일 보정에 재료 값을 더합니다.
  `k = 1 − (프로파일 수축% + 재료 수축%)/100`, `출력 구멍 = CAD·k − (구멍수축 + 재료 구멍값)`,
  `출력 핀 = CAD·k + (핀팽창 + 재료 핀값)`. 기성품은 실제 치수 그대로입니다.
  선택한 공정과 같은 공정의 활성 프로파일(내 보정값)이 있으면 그것을, 없으면 공정 프리셋을 씁니다.
- 재료 근사치: PLA 0 % / 0 / 0, PETG 0.2 % / +0.05 / +0.03, ABS/ASA 0.7 % / +0.02 / 0,
  TPU 0.2 % / +0.10 / +0.05, 표준 레진 0.3 % / +0.02 / +0.02 (수축 / 구멍 mm / 핀 mm).
- 코끼리발: 세로 관통 구멍은 베드에 닿는 첫 레이어에서 한쪽마다 프로파일의 코끼리발만큼 좁아집니다
  (슬라이서 보정을 켜면 0). 처짐: 가로 구멍은 천장이 프로파일의 처짐만큼 내려옵니다.
- **유효 간극** `c = min(몸통, 입구, 천장) − 핀` (가장 좁은 곳).
- 판정 경계는 선택한 공정의 기존 `fit_clearance` 표에서 가운데값으로 만듭니다
  (P = 압입 범위, S/L/O/F = 빡빡함/슬라이드/헐거움/자유 회전):

| 판정 | 조건 | FDM 0.4 | FDM 0.6 | 레진 |
|---|---|---|---|---|
| 안 들어감 | `c < P.min` | < −0.05 | < −0.05 | < −0.03 |
| 빡빡함 | `P.min ≤ c < (S+L)/2` | −0.05 … 0.15 | −0.05 … 0.20 | −0.03 … 0.075 |
| 쏙 끼워짐 | `(S+L)/2 ≤ c ≤ F+(F−O)/2` | 0.15 … 0.45 | 0.20 … 0.575 | 0.075 … 0.225 |
| 헐거움 | `c > F+(F−O)/2` | > 0.45 | > 0.575 | > 0.225 |

- 용도 구간도 같은 표에서 나눕니다: 압입/고정 `[P.min, (P.max+S)/2)`, 빡빡함 `[…, (S+L)/2)`,
  슬라이드 `[…, (L+O)/2)`, 회전 `[…, F+(F−O)/2]`. 판정 카드에 용도와 맞는지 함께 표시합니다.
- 원인(가장 많이 간극을 먹은 것: 구멍·핀·코끼리발·처짐)을 강조하고, **이유 한 문장**과
  **정확한 숫자가 들어간 해결책 하나**(예: “구멍을 5.00 → 5.40 mm로 키우세요”,
  “첫 레이어 코끼리발 보정 0.2 mm 켜기”)를 보여 줍니다. 해결책은 적용해 다시 계산했을 때
  용도에 맞는 경우에만 제안합니다(테스트로 모든 공정·용도·결합 형태를 확인).
- **추천 간극** 줄은 기존 `compute_fit` 결과(+ 코끼리발/처짐 여유)입니다.

### 비교 탭
`이 구성 A로 고정`을 누르면 지금 구성 전체가 A로 고정됩니다. A와 현재의 판정·출력 구멍·출력 핀·간극을
나란히 보여 주고 바뀐 칸을 색칠합니다. 장면에는 A의 핀이 반투명 회색 고스트로 남습니다.

### 기존 계산기 (계산기 · 보정·쿠폰 탭)

**프린터 프로파일** (계산기 탭 맨 위)
- 공정 프리셋(FDM 0.4 mm, FDM 0.6 mm, 레진 MSLA)을 고르면 기본 보정값이 채워집니다.
- 보정값: XY 구멍 수축(직경 기준 mm), 핀·탭 팽창(mm), 재료 수축(%), 엘리펀트 풋(첫 레이어, 참고용),
  수평 구멍 처짐(참고용).
- 프로파일은 여러 개를 이 브라우저에만 저장할 수 있고, JSON 파일로 내보내기/가져오기가 됩니다.
- **공유 링크**는 설정을 `#p=<base64>` URL 프래그먼트에 담습니다. 프래그먼트는 브라우저가 서버로 보내지 않습니다.

**끼워맞춤 계산기**
- 공칭 직경/폭, 형상(원형 구멍+축 / 사각 슬롯+탭), 등급(압입·빡빡함·슬라이드·헐거움·자유 회전),
  어느 쪽을 출력하는지(둘 다 / 축이 기성품 / 구멍이 기성품)를 고르면
  추천 CAD 구멍·축 크기, 직경·반경 간극, 설명, 간극을 과장한 단면도를 보여줍니다.
- “다각형 구멍 보정”을 켜면 N각형으로 내보낼 때 필요한 외접 직경 `d / cos(π/N)`을 알려줍니다.

**보정 (테스트 출력)**
- CAD 크기를 아는 구멍·핀을 출력하고 캘리퍼스로 잰 값을 한 줄에 한 쌍씩 입력합니다 (`5.0 4.82`).
- 구멍과 핀 각각 최소제곱 직선 `측정 = a·CAD + b`를 맞추고 잔차와 도출된 보정값을 보여줍니다.
- “프로파일에 적용”을 누르면 현재 프로파일에 반영됩니다.

**테스트 쿠폰 (STL)**
- 간극을 단계적으로 바꾼 구멍(또는 핀) 한 줄이 있는 판을 바이너리 STL로 만들어 내려받습니다.
- 각 단계는 돌기로 표시됩니다: 막대 = 5, 점 = 1 (왼쪽부터 1단계). 크기는 보정하지 않은 CAD 원래 값입니다.
- 원 분할 수(기본 48)로 삼각형 수를 조절합니다.

**나사 치트시트** — M2–M8의 셀프태핑 구멍, 관통 구멍, 열압입 인서트 구멍, 너트 맞변·트랩 크기.
일반적인 값일 뿐이며 인서트 구멍은 제조사 데이터시트를 확인하세요.

### 계산 방법과 한계
- 보정 모델: `출력 구멍 = CAD·k − 구멍수축`, `출력 핀 = CAD·k + 핀팽창`, `k = 1 − 수축률/100`.
  필요한 CAD 크기는 이 식을 거꾸로 풀어 구합니다.
- 기본 간극(직경, 출력 후): FDM 0.4 — 압입 −0.05…0, 빡빡함 0.10, 슬라이드 0.20, 헐거움 0.30, 자유 회전 0.40 mm.
  FDM 0.6은 조금 크게, 레진은 더 작게(0.05/0.10/0.15/0.20) 잡았습니다.
- “둘 다 출력”이면 간극을 구멍과 축에 반씩 나눕니다. 기성품 쪽은 공칭 그대로 두고 보정하지 않습니다.
- 보정: 구멍·핀 각각 일반 최소제곱으로 `a, b`를 구하고, 공통 배율 `k`는 기울기의 표본 수 가중 평균,
  오프셋은 `k`를 고정한 최소제곱 해(평균 `측정 − k·CAD`)입니다. 서로 다른 CAD 크기가 2개 미만이면 기울기를 1로 고정합니다.
- 한계: 선형 XY 모델일 뿐입니다. 레이어 높이, 방향, 벽 순서, 냉각, 수지 노광·후경화, 재료 흡습 등은 반영하지 않습니다.
  엘리펀트 풋과 수평 구멍 처짐은 계산기 탭에서는 안내 문구로, 부품 탭에서는 판정에 반영됩니다.
- 쿠폰 메쉬: 판은 하나의 닫힌(watertight) 매니폴드 셸이고, 표시 돌기는 판에 살짝 겹친 별도의 닫힌 상자입니다
  (슬라이서가 합칩니다).

### 로컬 빌드와 검증
```sh
rustup target add wasm32-unknown-unknown
cargo test                                   # 코어 + 웹 UI의 순수 함수 테스트
cargo clippy --all-targets -- -D warnings
trunk build --release                        # dist/ (public_url = /print-fit/), wasm < 600 KB
bash tools/privacy_check.sh                  # 개인정보 패턴 검사 ("clean" 이어야 함)
```
개발 중에는 `trunk serve --public-url /`.
자동 브라우저 테스트용으로 `window.__print_fit_probe(name)`이 `{from:[x,y], to:[x,y]}`(화면 좌표)를
돌려줍니다: `pin-size`(핀을 약 0.3 mm 키우는 드래그), `hole-size`. 모르는 이름은 `null`입니다.

### 라이선스
MIT — [LICENSE](LICENSE) 참고. Copyright (c) print-fit contributors.

---

## English

**“I modelled this hole and this pin. Printed on MY printer with MY material, will it go in?”**

print-fit shows the two parts on a 3D print bed, generated from your current numbers at their
predicted printed sizes, plays an insert animation and answers with one word:
**쏙 끼워짐 (slides in) / 빡빡함 (tight) / 안 들어감 (won't go in) / 헐거움 (loose)**.
It is a static Rust → WebAssembly app that runs **entirely in your browser** (no analytics,
no server, no runtime requests to other hosts, no external fonts or libraries). The UI is
Korean-first with an English toggle.

> **Honesty note:** every value is a **starting point**. Material values and compensation are
> generic approximations. Print a **test coupon** (보정·쿠폰 tab) and check on your own printer.

### Screen
- Desktop: WebGL2 print-bed scene with a floating verdict card, plus a side panel with tabs
  부품 (parts) / 계산기 (calculator) / 보정·쿠폰 (calibrate · coupon) / 비교 (compare).
  Mobile: scene on top, draggable bottom sheet with the same tabs. The page never scrolls.
- Scene: textured PEI plate with grid, bed edge, gantry and nozzle in the background, hemisphere +
  directional light, specular, fog, planar shadows. Parts show layer lines (process layer height),
  elephant-foot flare and horizontal-hole droop. Bought parts are metal / brass.
- **끼워보기 (insert):** the peg lifts, flips and slides in: full depth + green ring (fits), slows
  and stops near the bottom with an amber ring (tight, “힘주면 들어감”), stops at the culprit with a
  red ring (won't go in), or drops in and wobbles in proportion to the clearance (loose).
  Replays on every change; static under `prefers-reduced-motion`.
- **확대 단면 (magnified section):** section through the joint, gap exaggerated ×20 (less only if
  that would close the hole), labelled in mm.
- Orbit / pan / zoom with inertia (mouse + touch), double-click reset, view presets, hover
  highlight, labels anchored to the parts (CAD size → printed size).
- Drag the cyan dot on the peg end or the orange dot on the hole rim to change the CAD size in
  0.05 mm steps. Undo / redo with Ctrl+Z / Ctrl+Shift+Z or the buttons.
- Without WebGL2 a 2D section with the same handles is shown instead.

### Real-setup model (`fit_core::setup`)
Setup = process + material + joint + hole orientation + CAD hole + CAD pin (+ the real size of a
bought part) + intended use + slicer elephant-foot compensation. Printed sizes use the existing
profile compensation plus the material deltas (see the table above). A vertical through hole loses
`2 × elephant foot` at the bed unless compensation is on; a horizontal hole loses the droop. The
effective clearance is the minimum over those sections. Verdict thresholds come from the chosen
process's `fit_clearance` table (table above). The card states whether it suits the intended use,
gives one plain reason, highlights the culprit and gives one fix with the exact number, which is
only offered if re-predicting with it passes. The 추천 line is `compute_fit` plus the
elephant-foot / droop allowance. The compare tab pins setup A and tints changed cells; A's peg
stays in the scene as a translucent ghost.

### The calculator (계산기 and 보정·쿠폰 tabs)

**Printer profile** (top of the 계산기 tab)
- Pick a process preset (FDM 0.4 mm, FDM 0.6 mm, resin MSLA) to load default compensation.
- Compensation: XY hole shrink (mm, diametral), pin/tab growth (mm), material shrink (%),
  elephant foot (first layers, informational), horizontal-hole droop (informational).
- Keep several profiles (saved only in this browser), import/export them as a JSON file.
- **Share link** stores the profile in the URL fragment `#p=<base64>`; browsers never send the
  fragment to a server.

**Fit calculator**
- Choose nominal diameter/width, feature (round hole + shaft, or square slot + tab), fit class
  (press / snug / slide / loose / free spin) and which side is printed (both / shaft is a bought
  part / hole is a bought part). You get the recommended CAD hole and shaft sizes, diametral and
  radial clearance, a short explanation and a cross-section with the gap exaggerated.
- “Faceted hole correction” gives the circumscribed size `d / cos(π/N)` for holes exported as N-gons.

**Calibrate**
- Print holes and pins of known CAD size, measure with calipers, enter one pair per line (`5.0 4.82`).
- A least-squares line `measured = a·CAD + b` is fitted separately for holes and pins, with
  residuals and the derived compensation. “Apply to profile” writes it into the active profile.

**Test coupon (STL)**
- Generates a binary STL of a plate with a row of holes (or pegs) stepping the clearance.
- Steps are marked with bumps: a bar counts 5, a dot counts 1 (step 1 on the left). Sizes are raw,
  uncompensated CAD sizes. Segments per circle (default 48) control the triangle count.

**Screws** — M2–M8 self-tap hole, clearance hole, heat-set insert hole, nut across flats and nut
trap sizes. Typical values only; check your insert's datasheet.

### Math & limitations
- Compensation model: `printed_hole = cad·k − hole_shrink`, `printed_pin = cad·k + pin_grow`,
  `k = 1 − shrink/100`; CAD sizes are obtained by inverting it.
- Default diametral clearances (as printed), FDM 0.4: press −0.05…0, snug 0.10, slide 0.20,
  loose 0.30, free spin 0.40 mm. FDM 0.6 is slightly larger; resin is smaller (0.05/0.10/0.15/0.20).
- “Both printed” splits the clearance half/half. A bought part keeps its nominal size and is not compensated.
- Calibration: ordinary least squares per feature; the shared scale `k` is the sample-weighted mean
  slope, and each offset is the least-squares optimum with `k` fixed (`mean(measured − k·cad)`).
  With fewer than two distinct CAD sizes the slope is fixed to 1.
- Limitations: a linear XY model only. Layer height, orientation, wall order, cooling, resin
  exposure/post-cure and moisture are not modelled. In the calculator tab elephant foot and droop are advisory notes; the 부품 tab includes them in the verdict.
- Coupon mesh: the plate is one closed, manifold shell; tally bumps are separate closed boxes that
  slightly overlap the plate (slicers merge them).

### Local build & checks
```sh
rustup target add wasm32-unknown-unknown
cargo test
cargo clippy --all-targets -- -D warnings
trunk build --release           # static site in dist/ (public_url = /print-fit/)
bash tools/privacy_check.sh     # personal-data pattern check (must print "clean")
```
Test hook: `window.__print_fit_probe('pin-size' | 'hole-size')` returns `{from:[x,y], to:[x,y]}`
in client CSS pixels for a drag that grows that size by about 0.3 mm; unknown names return `null`.

### Project layout
- `crates/fit_core` — pure Rust: fit table, compensation, polygon correction, calibration,
  STL writer + coupon generator, profile JSON + URL sharing, screw table and the real-setup model
  (`setup.rs`). Unit tested.
- `crates/fit_web` — UI with plain `web-sys`:
  `gl.rs` / `math.rs` (small reusable WebGL2 renderer and camera math), `view3d.rs` (print-bed
  scene), `view3d/geom.rs` (host-tested geometry: layer-ridged meshes, insert poses, picking,
  section), `view2d.rs` (SVG fallback), `hud.rs` (verdict / reason / fix / compare text),
  `setup_ui.rs` (wiring), `render.rs` + `main.rs` (the calculator). Markup in `index.html`.
- `web/boot.js` — external loader so the Content-Security-Policy needs no `'unsafe-inline'`.

### License
MIT — see [LICENSE](LICENSE). Copyright (c) print-fit contributors.
