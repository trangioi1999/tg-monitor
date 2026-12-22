# Đặc tả: theo dõi subagent và agent khác

> Trạng thái: **bản nháp, chờ review**. Chưa có code nào cho tính năng này.
> Mockup (canvas, chỉ chủ sở hữu xem được): https://claude.ai/artifact/BvheLnjZ99x7jvraxCjAu4
> (màn 3 "Theo dõi subagent" và màn 4 "Từ đầu đến cuối").

## 1. Vấn đề

Khi một phiên Claude Code (ví dụ phiên `main`) gọi nhiều subagent, Claude Code chỉ
hiện một danh sách ngắn dưới ô nhập:

```
( ) general-purpose  Verifying button.stories.ts with verify.cjs   6m 36s · ↓ 92.2k tokens
```

Người dùng cần trả lời nhanh hai câu hỏi cho từng agent:

1. **Nó còn đang chạy không?** (hay đã xong, hay đang kẹt)
2. **Nó đang làm gì?** (bước hiện tại, và các bước trước đó)

Bên trong khung chat của Claude Code thì không sửa được danh sách đó: Claude Code tự vẽ
toàn bộ màn hình của nó, và bên ngoài chỉ có thể thêm vài dòng status line. Vì vậy
TG Monitor theo dõi agent **từ bên ngoài**, bằng cách đọc các file mà Claude Code ghi ra
máy, và hiển thị ở widget, ở một cửa sổ riêng, và ở một dòng tóm tắt trong status line.

## 2. Mục tiêu và không làm

### Mục tiêu
- Thấy ngay có agent nào đang chạy, trong phiên nào, mà không phải chuyển cửa sổ terminal.
- Với mỗi agent: trạng thái, việc được giao, bước đang làm, các bước đã làm, thời gian,
  số token.
- Báo khi tất cả agent của một phiên đã xong, và khi một agent có vẻ bị kẹt.
- Hiện cả **agent ngoài** mà Claude gọi (Kiro CLI, Antigravity, Codex CLI, Gemini CLI),
  ít nhất ở mức "đang chạy · bao lâu · Claude giao việc gì".
- **Không tốn token**: chỉ đọc file và danh sách tiến trình trên máy, không gọi API nào.

### Không làm
- Không sửa giao diện của Claude Code.
- Không điều khiển agent: không dừng riêng một subagent, không gửi tin nhắn cho nó.
  (Dừng cả phiên thì đã có sẵn trong danh sách phiên.)
- Không hiện **% tiến độ** của agent: Claude Code không có số này. Chỉ hiện thời gian và số bước.
- Không có trạng thái **chờ / xếp hàng**: Claude Code gọi agent là agent chạy ngay.
- Không lưu nội dung agent xuống đĩa: mọi thứ đọc ra chỉ nằm trong bộ nhớ.

## 3. Nguồn dữ liệu (đã kiểm tra trên Claude Code thật)

> Đã kiểm tra trên bản Claude Code của máy phát triển (Linux). Cần kiểm tra lại trên
> Windows trước khi phát hành (mục 12).

### 3.1 Thư mục của một phiên

```
<config>/projects/<thư mục dự án>/<session id>.jsonl          ← transcript phiên chính
<config>/projects/<thư mục dự án>/<session id>/subagents/
    agent-<agentId>.meta.json
    agent-<agentId>.jsonl                                     ← transcript của subagent
    agent-<agentId>.prefix.json                               ← không dùng
```

- `<config>` là `$CLAUDE_CONFIG_DIR`, nếu không có thì `~/.claude`. Hàm `projects_dir()`
  trong `src/providers/claude/transcript.rs` đã xử lý.
- `<thư mục dự án>` là đường dẫn làm việc, với mọi ký tự không phải chữ hoặc số đổi thành `-`
  (`project_folder()` đã có).
- `session id` của phiên đang chạy đã có sẵn: bridge status line ghi nó vào
  `claude-sessions/`, và `Transcripts` đã tìm ra file transcript của phiên.

### 3.2 `agent-<id>.meta.json`

Ví dụ thật:

```json
{"agentType":"web-fetch","isBuiltIn":true,"launchedWithDefaults":true,
 "description":"Read auto-compact window docs","toolUseId":"toolu_01K28Y1SV77AvetjAq7qjb18",
 "spawnDepth":1,"requestShape":"foreground","requestNonInteractive":true,
 "model":"claude-haiku-5-5","finished":true}
```

| Trường | Dùng cho |
|---|---|
| `agentType` | loại agent (`general-purpose`, `Explore`, `Plan`, `web-fetch`…) |
| `description` | tên ngắn của việc, hiện làm tiêu đề agent |
| `toolUseId` | nối với lệnh gọi `Agent`/`Task` trong transcript phiên chính |
| `spawnDepth` | 1 = do phiên chính gọi; lớn hơn = agent do agent khác gọi (lồng nhau) |
| `requestShape` | `foreground` hoặc chạy nền |
| `model` | model của agent |
| `finished` | `true` khi agent đã xong. **Chưa xong thì không có trường này** |

Đọc mọi trường là tùy chọn (`#[serde(default)]`): thiếu trường nào thì bỏ phần hiển thị
tương ứng, không báo lỗi.

### 3.3 `agent-<id>.jsonl`

Mỗi dòng một bản ghi JSON, Claude Code ghi nối dần khi agent làm việc. Các trường dùng:

- `type`: chỉ quan tâm `assistant` và `user`; bỏ qua `attachment`, `data-flow-records` và
  mọi loại khác.
- `timestamp`: giờ của bước.
- `isSidechain: true`, `agentId`: xác nhận đây là dòng của subagent.
- `message.content[]` của dòng `assistant`:
  - `{"type":"tool_use","name":"Bash","input":{…}}`: **một bước**. Tên công cụ và tham số
    chính được rút ra theo bảng ở mục 5.3.
  - `{"type":"text","text":"…"}`: agent viết chữ (thường là báo cáo cuối).
  - `{"type":"thinking"}`: đang suy nghĩ.
- `message.usage` của dòng `assistant`: `input_tokens`, `cache_read_input_tokens`,
  `cache_creation_input_tokens`, `output_tokens`. Số token của agent = tổng các phần input
  của lần gọi gần nhất cộng tổng output, cùng cách Claude Code tính để hiện `↓ 92.2k tokens`.
  (Cần đối chiếu với số Claude Code hiện, xem mục 13.)
- Dòng `user` có `{"type":"tool_result","tool_use_id":…}`: bước đó đã có kết quả.

Dòng đầu tiên (`type: user`, `message.content` là chuỗi) là **việc được giao** (prompt)
cho agent.

### 3.4 Transcript phiên chính

- Lệnh gọi agent: `tool_use` có `name` là `Agent` hoặc `Task`, `input` gồm
  `subagent_type`, `description`, `prompt`. `id` của nó bằng `toolUseId` trong meta.
- Agent xong: dòng `user` có `tool_result` với `tool_use_id` bằng id trên, kèm
  `toolUseResult` gồm `status`, `agentId`, `agentType`, `toolsUsed`…
  (Có trường hợp `toolUseResult` là chuỗi chứ không phải object: phải chấp nhận cả hai.)
- `transcript.rs` hiện đã nhận ra lệnh gọi `Agent`/`Task` và hiện "Running a subagent"
  làm trạng thái phiên. Tính năng này mở rộng từ đó.

### 3.5 Danh sách tiến trình

`src/monitor/scanner.rs` đã quét tiến trình, biết `pid`, `parent`, tên và đường dẫn file
chạy của từng tiến trình (lệnh `tg-monitor --scan` in ra đúng các thông tin này). Dùng để:

- biết một agent ngoài (mục 7) còn chạy không;
- nối tiến trình agent ngoài với phiên Claude đã chạy nó, qua chuỗi tiến trình cha.

## 4. Mô hình dữ liệu

Phác thảo kiểu Rust (tên có thể đổi khi làm):

```rust
/// Một agent của một phiên Claude: subagent của Claude hoặc agent ngoài do Claude chạy.
pub struct AgentRun {
    pub id: String,                 // agentId, hoặc tool_use id với agent ngoài
    pub session_id: String,         // phiên Claude cha
    pub kind: AgentKind,            // Subagent { agent_type } | External { tool: ExternalTool }
    pub title: String,              // description
    pub task: Option<String>,       // prompt, cắt ở ~2.000 ký tự, chỉ trong bộ nhớ
    pub model: Option<String>,
    pub depth: u8,                  // spawnDepth
    pub started_at: SystemTime,
    pub finished_at: Option<SystemTime>,
    pub state: AgentState,
    pub current: Option<AgentStep>, // bước gần nhất
    pub steps: VecDeque<AgentStep>, // tối đa 200 bước gần nhất
    pub step_count: u32,
    pub tokens: Option<u64>,
}

pub enum AgentState { Running, Silent, Done, Failed, Unknown }

pub struct AgentStep {
    pub at: SystemTime,
    pub tool: String,     // "Read", "Bash", "Grep", "WebFetch", "Thinking", "Writing"…
    pub target: String,   // "src/button/button.stories.ts", "npm run verify", …
    pub open: bool,       // chưa có kết quả
}

pub enum ExternalTool { Kiro, Antigravity, Codex, Gemini, Other(String) }
```

`ProviderStatus` của Claude có thêm danh sách `AgentRun` theo từng phiên, để widget,
cửa sổ Agents và bridge status line cùng dùng.

## 5. Quy tắc

### 5.1 Trạng thái

| Trạng thái | Điều kiện | Màu |
|---|---|---|
| **Đang chạy** | meta chưa có `finished`, và chưa có `tool_result` cho `toolUseId` trong phiên chính | xanh lá |
| **Im lặng** | đang chạy, nhưng không có dòng mới trong file của agent quá **2 phút** | vàng, kèm "im lặng 2m" |
| **Xong** | `finished: true`, hoặc phiên chính đã có `tool_result` | xám |
| **Lỗi** | `toolUseResult.status` báo lỗi, hoặc kết quả là lỗi công cụ | đỏ |
| **Không rõ** | tiến trình phiên chính đã thoát mà agent chưa xong | xám, ghi "phiên đã dừng" |

- Ngưỡng 2 phút để trong Settings (mục 8.6).
- Bước đang mở là bước có `tool_use` mà chưa có `tool_result`. Một bước `Bash` mở lâu
  (ví dụ chạy test) là bình thường: khi đó **không** coi là im lặng, mà hiện
  "Bash npm test · 3m".

### 5.2 Thời gian
- Bắt đầu: `timestamp` dòng đầu của `agent-<id>.jsonl` (nếu không có thì giờ tạo file).
- Kết thúc: `timestamp` của `tool_result` trong phiên chính (nếu không có thì dòng cuối của
  file agent).
- Đang chạy: đếm tới hiện tại, cập nhật mỗi giây khi cửa sổ Agents đang mở.

### 5.3 Rút gọn một bước để hiển thị

Dùng chung với `step_of()` hiện có trong `transcript.rs`, mở rộng thêm:

| Công cụ | Hiện là |
|---|---|
| `Read`, `Edit`, `Write`, `NotebookEdit` | tên công cụ + đường dẫn file, rút gọn tương đối với thư mục dự án |
| `Bash` | `description` nếu có, nếu không thì lệnh (dòng đầu, tối đa 80 ký tự) |
| `Grep` | `"pattern"` + `in <path>` |
| `Glob` | pattern |
| `WebFetch`, `WebSearch` | tên miền, hoặc câu tìm kiếm |
| `Agent`, `Task` | "Gọi agent: <description>" (agent lồng nhau) |
| `mcp__<server>__<tool>` | `<server> · <tool>` |
| `thinking` | "Đang suy nghĩ" |
| `text` cuối | "Đang viết báo cáo" |

Không hiện nội dung file, nội dung kết quả hay nội dung suy nghĩ: chỉ tên công cụ và
tham số chính.

## 6. Đọc file hiệu quả

Áp dụng đúng cách `Transcripts` đang làm cho phiên chính:

- Mỗi file agent: lần đầu đọc tối đa 1 MB cuối, sau đó **chỉ đọc phần mới thêm**, và không
  đọc nếu kích thước không đổi.
- Thư mục `subagents/` chỉ được liệt kê cho các phiên **đang chạy**.
- Nhịp đọc:
  - cửa sổ Agents đang mở: mỗi **1 giây**, chỉ phiên đang xem;
  - còn lại: theo nhịp quét phiên hiện có của widget.
- Agent đã xong thì ngừng đọc file của nó. Giữ trong bộ nhớ tới khi phiên kết thúc,
  sau đó bỏ (tối đa 50 agent mỗi phiên, bỏ agent xong cũ nhất trước).
- Bridge status line **không** liệt kê thư mục mỗi lần chạy. Nó chỉ đếm số file
  `*.meta.json` có và không có `finished` trong thư mục `subagents/` của phiên. Thao tác này
  đủ rẻ để chạy mỗi lần Claude Code vẽ lại dòng (mục 8.5).

Mục tiêu hiệu năng: thêm dưới 1 ms CPU cho mỗi lần quét khi có 10 agent đang chạy. Đo bằng
`--bench` như hiện có.

## 7. Agent ngoài: Kiro, Antigravity, Codex, Gemini

Claude Code không có sẵn cách gọi các agent này. Claude chỉ gọi được chúng qua:

1. **Công cụ `Bash`**: `kiro-cli chat …`, `agy …`, `codex exec …`, `gemini -p …`.
2. **MCP server**: công cụ tên `mcp__<server>__<tool>`.

### 7.1 Nhận ra
Trong transcript phiên chính, **và** trong transcript của từng subagent (vì subagent cũng có
thể gọi):

- `Bash` có lệnh chứa một trong các tên chương trình: `kiro-cli`, `kiro`, `agy`, `antigravity`,
  `codex`, `gemini`. So khớp theo **tên chương trình** ở đầu lệnh hoặc sau `&&`, `;`, `|`,
  không so khớp chuỗi tùy tiện (để `grep codex README.md` không bị nhận nhầm).
- MCP: tên server chứa `kiro`, `antigravity`, `codex`, `gemini`.
- Danh sách tên lấy từ mô tả provider đã có (`Descriptor` trong `src/providers/`), cộng với
  `extra_process_names` trong settings.

### 7.2 Hiển thị ở mức cơ bản (làm được ngay)
- Tiêu đề: tên agent ngoài + "do Claude gọi".
- Việc được giao: prompt trong lệnh (đối số sau `chat`, `exec`, `-p`), nếu không có thì cả lệnh.
- Trạng thái: đang chạy khi bước `Bash`/MCP chưa có `tool_result`. Đối chiếu thêm với
  danh sách tiến trình: tiến trình tên đó có tổ tiên là tiến trình Claude của phiên.
- Thời gian chạy, và kết quả trả về là thành công hay lỗi (mã thoát nếu có).
- Claude chạy nó ở chế độ nền (`run_in_background`): `tool_result` trả về ngay, nên trạng thái
  lấy theo tiến trình còn sống hay không.

### 7.3 Chi tiết bên trong (chưa xác minh)
Đọc được agent ngoài đang làm gì bên trong chỉ khi nó tự ghi nhật ký phiên ra file:

| Công cụ | Nhật ký phiên | Trạng thái |
|---|---|---|
| Codex CLI | `~/.codex/sessions/…` (theo hiểu biết hiện tại) | cần kiểm tra định dạng |
| Kiro CLI | chưa biết | cần kiểm tra trên máy người dùng |
| Antigravity | chưa biết | cần kiểm tra trên máy người dùng |
| Gemini CLI | chưa biết | cần kiểm tra |

Cách tìm hiểu mà không làm phiền người dùng: ở bản đầu, khi phát hiện một agent ngoài đang
chạy, TG Monitor ghi vào `tg-monitor.log` các **đường dẫn** (không ghi nội dung) của file
mới tạo hoặc mới đổi trong `~/.kiro`, `~/.codex`, `~/.gemini` và thư mục dữ liệu của
Antigravity trong lúc agent chạy. Từ log đó quyết định có làm mức chi tiết cho công cụ nào.
Việc ghi log này bật/tắt được trong Settings và chỉ chạy khi có agent ngoài.

## 8. Giao diện

### 8.1 Pill (widget thu gọn)
- Có agent đang chạy: thêm chip xanh `● 3 agents` cạnh số %.
- Có agent im lặng: chip vàng `● 3 agents · 1 im lặng`.
- Tất cả đã xong: chip xám `✓ 3 xong`, tắt khi người dùng mở cửa sổ Agents hoặc sau 10 phút.
- Bấm chip: mở cửa sổ Agents của phiên có agent mới nhất.
- Thẻ hover của pill thêm một dòng cho mỗi phiên có agent.

### 8.2 Widget mở rộng: danh sách phiên
- Phiên có agent: dòng phụ `3 agents · 2 đang chạy ›`.
- Bấm: mở cửa sổ Agents của phiên đó.
- Không vẽ cả danh sách agent trong widget để widget giữ gọn. (Mockup 2b có phương án vẽ
  trong widget; chọn cửa sổ riêng, xem mục 11.)

### 8.3 Cửa sổ Agents
Cửa sổ riêng của TG Monitor, vẽ cùng cách với cửa sổ Settings (winit + tiny-skia), mặc định
mở cạnh widget, nhớ vị trí và kích thước.

**Đầu cửa sổ**
- Tên phiên (tên đặt bằng `/rename`, nếu không có thì tên thư mục) · terminal hoặc editor đang chạy phiên.
- `● 2 đang chạy · 1 xong` · tổng thời gian · tổng token.
- Nhiều phiên có agent: một hàng tab, mỗi phiên một tab.

**Cột trái: danh sách agent** (mới nhất ở trên, agent đang chạy luôn ở trên agent đã xong)
- Chấm trạng thái · tiêu đề · thời gian.
- Dòng bước hiện tại (font chữ đều, cắt bằng dấu ba chấm).
- `loại · N bước · token`.
- Agent lồng nhau thụt vào dưới agent cha.
- Agent ngoài có nhãn `Kiro`, `Codex`… thay cho loại.

**Cột phải: agent đang chọn**
- Tiêu đề, nhãn trạng thái, `loại · model · thời gian · token · số bước`.
- Ô **Đang làm**: bước hiện tại và cách đây bao lâu. Xong: "Xong lúc 10:43:10".
- **Các bước** (mới nhất ở trên): giờ · công cụ · đích. Tối đa 200 bước.
- **Việc được giao**: prompt, thu gọn 4 dòng, bấm để mở rộng.
- Nút: **Mở thư mục dự án**, **Mở transcript của agent** (mở file `.jsonl` bằng ứng dụng mặc
  định), **Sao chép kết quả** (chỉ khi xong; lấy chữ cuối của agent).

**Bàn phím**: ↑/↓ chọn agent, Tab qua lại hai cột, Enter mở rộng prompt, Esc đóng cửa sổ.

### 8.4 Luồng từ đầu đến cuối (màn 4 của mockup)
1. Gõ yêu cầu trong phiên `main`: chưa có gì thay đổi.
2. Claude gọi 3 subagent: pill hiện chip `● 3 agents`. Không có gì tự bật lên.
3. Bấm chip: cửa sổ Agents mở cạnh terminal, 3 agent đang chạy, bước đổi mỗi giây.
4. Một agent xong (xám), một agent im lặng 2 phút (vàng), chip thành `● 2 đang chạy`.
5. Cả 3 xong: thông báo Windows "3 agents ở main đã xong · 4m 05s", chip `✓ 3 xong`,
   cửa sổ vẫn mở để xem lại.

### 8.5 Status line
Thêm một dòng tóm tắt, **chỉ khi phiên có agent**:

```
3 agents · 2 đang chạy · 1 xong
```

- Lấy bằng cách đếm file meta (mục 6), không đọc transcript agent, để status line vẫn nhanh.
- Chỉ cập nhật khi Claude Code vẽ lại status line, nên không đổi từng giây.
- Bật/tắt trong Settings.

### 8.6 Settings (tab mới hoặc thêm vào tab Agents)
- Hiện chip agent trên pill: bật/tắt (mặc định bật).
- Tự mở cửa sổ Agents khi phiên gọi từ N agent trở lên: tắt / 2 / 3 / 5 (mặc định tắt).
- Báo "im lặng" sau: 1 / 2 / 5 phút (mặc định 2).
- Thông báo khi tất cả agent của phiên xong: bật/tắt (mặc định bật).
- Dòng agent trong status line: bật/tắt (mặc định bật).
- Ghi log thư mục của agent ngoài (mục 7.3): bật/tắt (mặc định bật ở bản thử).

### 8.7 Thông báo hệ điều hành
TG Monitor **chưa có** mã gửi thông báo (hiện chỉ có tray). Cần thêm:
- Windows: toast qua Windows Runtime (`windows` crate, `UI.Notifications`); app cần
  AppUserModelID, nên chỉ bật cho bản đã cài (`Install on this computer`).
- macOS: `UNUserNotificationCenter`; bản ký ad hoc có thể không được cấp quyền. Nếu không gửi
  được thì bỏ qua và ghi log.
- Bấm thông báo: mở cửa sổ Agents của phiên đó.
- Mỗi phiên tối đa một thông báo cho mỗi đợt agent.

## 9. Riêng tư và an toàn

- Chỉ đọc file trong thư mục cấu hình của Claude Code, và (mục 7.3) liệt kê tên file trong
  thư mục của agent ngoài. Không đọc file mã nguồn của dự án.
- Prompt và các bước chỉ nằm trong bộ nhớ, không ghi ra đĩa, không ghi vào log. Log chỉ có
  số đếm và đường dẫn.
- Không gửi gì lên mạng.
- Nội dung trong transcript là dữ liệu: chỉ hiển thị dạng chữ thuần, không diễn giải hay chạy.

## 10. Trường hợp đặc biệt

- **Định dạng file đổi theo phiên bản Claude Code**: mọi trường đều tùy chọn; dòng không
  đọc được thì bỏ qua. Không đọc được gì thì hiện "Không đọc được chi tiết agent ở bản
  Claude Code này" và vẫn hiện số agent từ transcript phiên chính.
- **Phiên được tiếp tục** (`--resume`, `--continue`): cùng session id, agent cũ đã xong
  không hiện lại trong chip; cửa sổ Agents chỉ hiện agent của lượt hiện tại (gọi sau lần
  khởi động tiến trình Claude).
- **Agent lồng nhau** (`spawnDepth` > 1): thụt vào dưới agent cha (nối qua `toolUseId` của
  lệnh gọi `Agent` trong transcript của agent cha).
- **Nhiều phiên cùng gọi agent**: mỗi phiên một tab; chip trên pill đếm tổng.
- **Phiên bị đóng giữa chừng**: agent chưa xong chuyển "Không rõ · phiên đã dừng".
- **Worktree, `CLAUDE_CONFIG_DIR`, đường dẫn Windows có dấu cách hoặc dạng 8.3**: dùng lại
  các hàm đã xử lý ở phần phiên và status line.
- **File rất lớn**: áp giới hạn đọc ở mục 6; bản ghi lớn hơn 1 MB bị bỏ qua.
- **Thư mục `subagents/` không có** (bản Claude Code cũ): chỉ dựa vào transcript phiên chính;
  hiện được tên agent, trạng thái và thời gian, không có các bước.

## 11. Quyết định đã chốt và cần review

| # | Nội dung | Đề xuất | Trạng thái |
|---|---|---|---|
| 1 | Chi tiết agent hiện ở đâu | Cửa sổ Agents riêng, mở từ chip trên pill hoặc từ dòng phiên | chờ review |
| 2 | Ô chia đôi trong terminal (`tg-monitor watch`) | Để sau; làm lại từ cùng mô hình dữ liệu nếu cần | chờ review |
| 3 | Cửa sổ có tự mở không | Không, mặc định phải bấm chip | chờ review |
| 4 | Ngưỡng "im lặng" | 2 phút | chờ review |
| 5 | Thông báo khi tất cả xong | Có, mặc định bật | chờ review |
| 6 | Dòng agent trong status line | Có, chỉ khi phiên có agent | chờ review |
| 7 | Agent ngoài | Mức cơ bản cho tất cả; chi tiết bên trong tùy log (mục 7.3) | chờ review |

## 12. Kiểm thử

- **Unit test** với transcript mẫu, rút từ file thật rồi bỏ nội dung riêng tư:
  - meta có và không có `finished`; thiếu trường; trường lạ;
  - nối `toolUseId` ↔ `tool_result`, kể cả `toolUseResult` dạng chuỗi;
  - rút gọn bước cho từng công cụ ở mục 5.3;
  - nhận ra agent ngoài: đúng với `kiro-cli chat "…"`, `cd x && codex exec …`;
    không nhận nhầm `grep codex README.md`, `cat gemini.md`;
  - trạng thái im lặng theo thời gian giả lập;
  - đọc phần mới của file đang được ghi nối, và dòng ghi dở.
- **Kiểm tra trên Windows** trước khi phát hành:
  - Claude Code trên Windows có ghi `subagents/` giống Linux không;
  - đường dẫn `C:\Users\…\.claude\projects\C--work-ui-kit\…` tính đúng không;
  - nối tiến trình agent ngoài với phiên qua tiến trình cha (Git Bash chen giữa).
- **Đo hiệu năng** bằng `--bench` với 10 agent đang ghi file liên tục.

## 13. Câu hỏi mở

1. Số token Claude Code hiện cho agent (`↓ 92.2k tokens`) được tính thế nào? Cần đối chiếu
   với cách tính ở mục 3.3 trên vài agent thật.
2. Agent chạy nền: Claude Code có ghi `requestShape` khác `foreground` và có `finished` như
   agent thường không?
3. Kiro CLI và Antigravity có ghi nhật ký phiên ra file không, ở đâu, định dạng gì (mục 7.3)?
4. Có cần lọc agent theo loại (ẩn `web-fetch`, `Explore`) không?

## 14. Các bước triển khai

1. **Đọc dữ liệu**: `src/providers/claude/agents.rs`, gồm đọc meta, đọc dần `agent-*.jsonl`,
   nối với transcript phiên chính, trạng thái. Unit test đầy đủ. Thêm vào `--scan` để
   kiểm tra trên máy thật.
2. **Status line**: dòng tóm tắt (mục 8.5). Nhỏ, kiểm chứng được sớm trên Windows.
3. **Pill và dòng phiên**: chip và dòng `N agents ›`.
4. **Cửa sổ Agents**: danh sách, chi tiết, bàn phím, nhớ vị trí.
5. **Thông báo** Windows và macOS.
6. **Agent ngoài** mức cơ bản, cùng log thư mục (mục 7.3).
7. **Settings** cho các tùy chọn ở mục 8.6.
8. Cập nhật README và `docs/ARCHITECTURE.md`.

Mỗi bước là một bản build Windows riêng để thử dần.
