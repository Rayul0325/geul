# geul (글) — 베타

**한글 프로그램 없이 .hwp와 .hwpx 문서를 만들고 고치는 도구입니다.** Claude Code, Codex 같은 AI 도구에 붙여 쓰거나 터미널에서 바로 씁니다. 창을 열어 클릭하는 화면(UI)은 아직 없습니다.

> **베타입니다.** 중요한 문서는 결과를 한글에서 한 번 열어 보고 쓰세요. 원본은 바꾸지 않고 늘 새 파일로 저장합니다.
>
> *English: a beta command-line tool and MCP server that creates and edits Korean HWP/HWPX documents without Hancom Office. The original file is never changed. Messages are in Korean.*

## 되는 것
- **새 문서 만들기**와 **있는 문서 고치기**(여러 가지를 한 번에)
- 문단: 넣기, 고치기, 지우기, 옮기기, 찾아 바꾸기
- 모양: 굵게, 기울임, 밑줄, 크기, 색, 글꼴, 정렬, 줄 간격, 들여쓰기
- 표: 만들기, 줄·칸 넣기와 지우기, 합치기, 나누기, 칸 폭, 바탕색
- 그림 넣기(PNG, JPG), 쪽 나누기
- 글과 표 읽기, 찾기, 쪽을 그림(PNG)으로 보기, 두 문서 견주기
- 양식의 빈칸 채우기

## 아직 못 하는 것
- **수식, 머리말·꼬리말, 쪽 번호, 각주**는 있는 그대로 두기만 하고, 새로 넣거나 고치지 못합니다. 캡션, 용지 설정, 글상자, 표 안의 표도 같습니다
- **고치지 않고 거절하는 문서가 있습니다.** 저장하면 잃는 것(묶인 그림의 링크, 일부 설정 등)이 있는 문서입니다. 무엇을 잃는지 알려 주고 멈춥니다. 시험한 표본에서는 스무 개에 한 개쯤이었습니다
- HWP 3.0, 암호나 배포용 잠금, 변경 추적이 든 문서는 고치지 못합니다
- PDF나 DOCX로 바꾸지 못합니다
- 양식에서 빈칸을 스스로 찾는 기능(`blank list`)은 네 곳에 한 곳쯤 놓칩니다. 채우기 전에 사람이 봐야 합니다
- 쪽 그림은 한글과 줄 나눔이 조금 다를 수 있고, 한글 글꼴이 없는 컴퓨터에서는 **그림에 글자가 아예 안 보입니다**(문서에는 그대로 있음). 우분투라면 `sudo apt install fonts-noto-cjk`로 글꼴을 넣으세요

## 설치
[Rust](https://rustup.rs) 1.93.1 이상이 있어야 합니다. 맥에서는 애플 개발 도구도 있어야 합니다(없으면 `xcode-select --install`). 처음 한 번은 5~10분쯤 걸립니다.

```bash
cargo install --locked --git https://github.com/Rayul0325/geul geul
geul --version
```

맥(애플 실리콘)과 리눅스(우분투 26.04, x86_64, 윈도우의 WSL 안)에서 설치와 자동 시험을 확인했습니다. 윈도우에서 바로 쓰는 것은 아직 확인하지 않았습니다. 지울 때는 `cargo uninstall geul`.

## 바로 해 보기
```bash
geul doc new 당번표.hwp --steps '[
  {"do": "insert", "text": "청소 당번표", "look": {"bold": true, "size": 20, "align": "center"}},
  {"do": "table", "rows": [["요일", "구역"], ["월", "교실"], ["화", "복도"]], "header": true}
]'
geul doc outline 당번표.hwp            # 문단 p1, 표 t1, 칸 t1r2c1 같은 번호와 sha256을 보여 줌
geul doc edit 당번표.hwp --sha256 <위에서 본 값> --out 당번표-수.hwp \
  --steps '[{"do": "insert_rows", "at": "t1", "after": 3, "rows": [["수", "창틀"]]}]'
geul doc pages 당번표-수.hwp --out 그림  # 쪽 그림으로 확인
```

할 수 있는 일의 전체 목록은 [skill/geul/SKILL.md](skill/geul/SKILL.md)와 `geul tool help doc.edit`에 있습니다.

## AI 도구에 붙이기
```bash
claude mcp add --scope user geul -- geul mcp      # Claude Code
codex mcp add geul -- geul mcp                    # Codex
```

이 저장소의 `skill/geul` 폴더를 쓰는 AI 도구의 스킬 폴더에 복사하면 쓰는 법도 함께 알게 됩니다(Claude Code는 `~/.claude/skills/geul`, Codex는 `~/.codex/skills/geul`). 그다음에는 말로 시키면 됩니다.

> 「다운로드에 있는 계획서.hwp에서 5월 9일을 5월 16일로 바꾸고, 시간표에 점심 줄을 넣어줘.」

MCP는 `~/Downloads`, `~/Documents`, `~/Desktop`의 파일만 다룹니다. 바꾸려면 `~/.config/geul/config.json`에 `{"folders": ["~/다른 폴더"]}`를 적습니다.

## 지키는 것
- **원본을 바꾸지 않습니다.** 같은 이름의 파일이 있으면 덮어쓰지 않고 멈춥니다
- **「됐다」고만 하지 않습니다.** 한 일마다 다시 읽어 확인합니다. 하나라도 안 되거나 부탁하지 않은 곳이 달라지면 저장하지 않습니다
- **아무것도 밖으로 보내지 않습니다.** 다만 AI 도구가 읽은 문서의 글은 그 AI 회사로 갑니다
- 새 파일 옆에 `<이름>.geul.json`이 생깁니다. 무엇을 바꿨는지 적은 기록이고 문서의 글과 컴퓨터 계정 이름이 들어 있으니, 문서를 남에게 줄 때 함께 보내지 마세요
- 원본과 새 파일의 자리, 확인값, 컴퓨터 계정 이름은 `~/.local/state/geul/log.jsonl`에도 남습니다(문서 내용은 없음)
- 새로 만든 .hwp의 「지은이」는 비워 둡니다. .hwpx에는 엔진 이름(`rhwp`)이 들어갑니다. 있던 문서를 고치면 원래 지은이가 그대로 남습니다

## 얼마나 확인했나
- 자동 시험 72개. 무작위로 고친 뒤 결과를 견주는 시험이 들어 있습니다
- 지어낸 문서 10개의 첫 쪽을 한글(맥, 12.30.0)의 미리 보기 기능으로 그려 보니 부탁한 대로였습니다. 2쪽부터는 이렇게 확인하지 못했습니다
- 엔진(rhwp) 저장소의 표본 문서 264개에 열 가지쯤의 고치기를 하나씩 해 보니, 여섯 번에 다섯 번은 저장했고 나머지는 까닭을 알리고 거절했습니다. 엔진을 만들 때 쓰인 문서라 다른 문서에서는 이보다 못할 수 있습니다
- 한글에서 연 뒤 고쳐서 다시 저장하는 것은 아직 확인하지 않았습니다

## 고마운 것들
문서를 읽고, 배치하고, 저장하는 일은 [rhwp](https://github.com/edwardkim/rhwp)(Edward Kim, MIT)가 합니다. geul은 그 위에서 AI가 틀리지 않게 고치도록 돕습니다. 다른 부품과 글꼴의 고지는 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)에 있습니다.

본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다. 한글과컴퓨터와는 관계가 없는 개인 작품입니다.

## 라이선스
Copyright 2026 Rayul. [Apache License 2.0](LICENSE)에 따라 누구나 쓰고, 고치고, 나눌 수 있습니다. 아무 보증 없이 있는 그대로 드립니다.
