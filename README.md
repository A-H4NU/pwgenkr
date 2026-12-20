# pwgenkr

[pwgen](https://sourceforge.net/projects/pwgen/)에 영감을 받은, 읽기 쉬운 한글 비밀번호를 생성합니다.

> [!CAUTION]
> 혹시 실제로 사용하고 싶으시다면 그 전에 아래의 `보안 상 유의점` 섹션을 참조하시기 바랍니다.

## 설계 및 암호학적 성질

* **2차 자모 스트림 모델:** 한글 음절을 초성, 중성, 종성 세 종류 토큰의 조합으로 보고 미리 학습된 모델(간단한 Markov 체인)이 마지막 두 개의 토큰으로부터 다음 토큰을 샘플링합니다.

* **엔트로피 기반 길이 결정:** 매 단계마다 선택된 transition의 surprisal $I(x_j\mid s)=\log_2(W/w_j)$를 누적하며, 완전한 음절 경계에서 목표 엔트로피 이상에 도달하면 생성을 종료합니다. 토큰 스트림에서 한글 음절로의 대응이 injective하고 종료 조건이 prefix-free tree를 형성하므로, 생성되는 모든 비밀번호는 다음 성질을 만족합니다.

$$H_\infty=-\log_2\left(\max_w P(w)\right)\ge B$$

* **음절 경계 숫자/특수문자 삽입 (`-n`, `-y`):** 숫자(`-n`)나 특수문자(`-y`) 옵션을 활성화하면 생성된 $m$개 음절의 $m+1$개 경계에 문자를 삽입합니다. 최악 surprisal $E_{\min}(m)$을 목표 엔트로피 $B$에 합산하여 $H_\infty \ge B$를 정확히 보장합니다.

* **음운 변동 방지 규칙:** 발음과 표기가 일치하도록 자모와 음절 경계에 다음 제약을 적용합니다.
  * 초성: 기본 자음 14개 (`ㄱ, ㄴ, ㄷ, ㄹ, ㅁ, ㅂ, ㅅ, ㅇ, ㅈ, ㅊ, ㅋ, ㅌ, ㅍ, ㅎ`)
  * 중성: 현대 한국어에서 발음이 구별되는 모음 13개만 허용 (`ㅏ, ㅑ, ㅓ, ㅕ, ㅗ, ㅛ, ㅜ, ㅠ, ㅡ, ㅣ, ㅘ, ㅝ, ㅢ`)
  * 종성: 음절의 끝소리 규칙에 따른 7개 받침(`ㄱ, ㄴ, ㄷ, ㄹ, ㅁ, ㅂ, ㅇ`)만 허용
  * 음절 경계 제약: 첫음절 외 `ㅇ` 초성 금지 (연음 및 모음 충돌 방지), 유음화(`ㄴ`$\leftrightarrow$`ㄹ`) 금지, 비음화(`{ㄱ, ㄷ, ㅂ}` 뒤 `{ㄴ, ㅁ}`) 금지

## 디렉토리 구조

```text
pwgenkr/
├── Cargo.toml
├── assets/
│   └── ko_markov.bin          # Compile time에 embed되는 pretrained transition model
└── crates/
    ├── pwgenkr-core/          # Token encoding, CSR validation, weighted CSPRNG generator, zeroize buffer
    ├── pwgenkr-train/         # Streaming offline corpus trainer
    └── pwgenkr-cli/           # Standalone `pwgenkr` CLI binary
```

## 설치 및 사용법

### Source Build 및 설치

```bash
git clone https://github.com/A-H4NU/pwgenkr.git --depth 1
cd pwgenkr
cargo install --path crates/pwgenkr-cli
```

### 비빌번호 생성

```bash
# 최소 70 bits min-entropy를 만족하는 한글 password 1개 생성 (기본값)
pwgenkr

# Target min-entropy(-b) 및 생성 개수(마지막 위치 인자) 지정
pwgenkr -b 80 3

# 숫자(-n) 및 특수문자(-y)를 각각 최소 1개 이상 포함
pwgenkr -n -y 3

# 특수문자 집합 단계 지정 (--symbols-level: 0=기본 13자, 1=확장 26자, 2=전체 ASCII 특수문자 32자)
pwgenkr -y --symbols-level 1 3

# 두벌식 QWERTY ASCII만 출력(-q)
pwgenkr -b 75 -q -n -y

# 표준 입력 첫 줄(한글 음절·숫자·ASCII 특수문자)을 두벌식 QWERTY로 변환 (다른 옵션과 병용 불가)
echo '가나다1!' | pwgenkr --convert-to-qwerty
```

### 보안 상 주의점

* 비밀번호 사용처가 숫자나 특수문자를 요구할 경우 `-n`, `-y`(및 `--symbols-level`) 옵션을 사용하거나, 생성된 비밀번호 끝에 정적인 문자열을 붙여도 됩니다. (e.g. `가나다라1!`)

* 다음과 같은 행동은 생성된 비밀번호를 덜 안전하게 합니다.
  * 비밀번호를 여러 개 생성하고 그 중에 외우기 쉬운 비밀번호를 골라 쓰는 행위
  * `-b`(비트 수 옵션)을 이용하여 낮은 ($<40$) 엔트로피를 사용하는 행위
  * 생성된 비밀번호를 터미널에 계속 놔두는 행위

* 생성된 비밀번호가 터미널이나 셸 기록에 남지 않도록 단일 비밀번호를 클립보드 유틸리티로 직접 pipe하는 것을 권장합니다.

```bash
# Wayland의 경우
pwgenkr -b 80 | tr -d '\n' | wl-copy

# X11의 경우
pwgenkr -b 80 | tr -d '\n' | xclip -selection clipboard

# less로 pipe해서 외우기
pwgenkr -b 80 | less
```

## 커스텀 모델

`assets/ko_markov.bin`은 `pwgenkr` binary에 compile time에 정적으로 포함됩니다. 직접 준비한 UTF-8 한국어 corpus로 모델을 다시 학습하려면 다음 명령을 실행합니다.

```bash
cargo run --release -p pwgenkr-train -- --corpus /path/to/corpus.txt
```

Training 과정에서는 Top-$K$ pruning 이후 sink removal과 `starts` 기준 reachability pruning을 수행하여 dead-end와 도달 불가능한 state를 제거합니다. `--temperature inf`를 전달하면 weight를 모두 $1$로 두어 uniform model을 생성할 수 있습니다. Model 재생성 후에는 `pwgenkr-cli`를 다시 build해야 변경 사항이 반영됩니다.

### 기본 모델 출처

저장소에 포함된 `assets/ko_markov.bin`은 한국어 위키피디아 덤프([261201 덤프](https://dumps.wikimedia.org/kowiki/20261201/kowiki-20261201-pages-articles-multistream.xml.bz2)를 [WikiExtractor](https://github.com/WikiExtractor/wikiextractor)로 추출한 것, [구글 드라이브](https://drive.google.com/file/d/1C0t5_u_uhLy8Q8SHg2ZjtgckfPZFfKWX/view?usp=sharing))를 대상으로 기본 hyperparameter 설정을 적용하여 생성되었습니다. (`--help` 플래그로 hyperparamter들을 볼 수 있습니다.)

## Security 고려 사항

* 이 프로젝트는 외부 제3자의 정식 audit을 거치지 않은 취미용 프로그램입니다.
* 무의미한 음절 조합을 목표로 설계되었으나, 생성된 문자열의 2음절 window 등이 우연히 실제 한국어 단어와 일치할 수 있습니다.
* 터미널이나 클립보드 관리가가 별도로 유지하는 메모리까지 제어하지 않습니다.

## License

[MIT](LICENSE-MIT) 또는 [Apache-2.0](LICENSE-APACHE) 중 원하는 license를 선택하여 사용할 수 있습니다.

## AI Usage

이 프로그램을 제작할 때 Gemini 4 Neon이 사용되었습니다.
