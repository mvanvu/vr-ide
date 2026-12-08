# Tổng hợp tính năng vr-ide

Nguồn: README.md sau khi cập nhật WS2. "(mới)" đánh dấu phần WS2 thêm vào.

## Nền tảng
- IDE nhẹ viết bằng Rust, không có chế độ (non-modal), mỗi lệnh một phím, tốn ít bộ nhớ (khung hình đầu ~23 ms, ~5 MB RSS).
- Chạy trên Linux: cửa sổ riêng (X11/Wayland) hoặc trong terminal (`--tui`, SSH, console).
- Gõ tiếng Việt qua IME (IBus, Fcitx); chỉnh font cửa sổ (`font_family`, `font_size`, `line_height`).
- Cài từ gói Debian (Ubuntu 24.04+, amd64) bằng một lệnh, cập nhật qua `apt upgrade` hoặc `vr-ide-update`, có chữ ký; hoặc cài từ mã nguồn bằng `scripts/install.sh`.
- Lối tắt trên menu ứng dụng (`--install-desktop`), mở lại phiên cũ bằng `--session`.
- Màn hình chào: thẻ lịch âm dương Việt Nam, đồng hồ CPU/RAM/đĩa, file và workspace gần đây, tài khoản AI.
- Lịch trên màn hình chào có ô ngày viền mảnh, ngày dương trên ngày âm, Chủ nhật viền hồng, hôm nay tô màu (mới).
- Mở không cần thư mục; thêm workspace bằng `shift+f1` hoặc nút `+ Add workspace` mà không hỏi gì và không đóng phiên AI/terminal đang chạy (mới).
- Thêm thư mục nằm trong workspace bị từ chối bằng một thông báo, không hỏi gì (mới).
- Bộ chọn thư mục ngay trong IDE (chỉ liệt kê thư mục, có lọc, gõ đường dẫn, hiện thư mục ẩn).

## Soạn thảo
- Tab, mở theo đường dẫn, tạo file mới (tạo ngay trên đĩa), Save / Save As, nạp lại từ đĩa.
- Mặc định chế độ đọc (`ctrl+i` để sửa, `esc` quay lại), tránh gõ nhầm vào file.
- Undo/redo, chọn vùng, dòng dài, file lớn (100 MB mở được).
- Tô màu cú pháp bằng tree-sitter, thêm ngôn ngữ qua `languages.toml`.
- Bảng lệnh (`F1`) và lệnh gạch chéo (`/run`, `/ai`, `/ws`, `/theme`, `/help`...), `tab` để hoàn thành.
- Nhảy tới dòng, tab trước/sau, đóng tab bằng nút `x` hoặc `ctrl+w`.
- Tự nạp lại khi file đổi trên đĩa; nếu có sửa chưa lưu thì hỏi Reload hoặc Keep mine.
- Một câu hỏi duy nhất khi thoát (Save all / Discard / Cancel), gồm cả terminal, phiên AI và dọn dẹp đang chạy.

## Tìm kiếm
- Một ô tìm/thay `ctrl+f` cho File hoặc Project, kết quả liệt kê bên dưới.
- Truy vấn: `foo`, `foo/i`, `/regex/`, `/regex/i`, `a\/b`.
- Thay thế nhiều file luôn có xem trước, bỏ chọn từng file, hộp xác nhận mặc định Cancel.
- Go to File tìm mờ theo tên (`ctrl+p`, hoặc `space space` ở chế độ đọc).
- Tìm/thay trong thư mục workspace đang dùng (`ctrl+shift+f` / `ctrl+shift+r`).
- Không tìm trong file khớp `.gitignore`; file ẩn vẫn được tìm.

## Explorer
- Cây thư mục tô màu theo loại file; tạo, đổi tên, copy, cắt, dán, xóa vào thùng rác hệ thống.
- Menu chuột phải với các thao tác tương ứng, kèm phím tắt.
- Nhiều thư mục trong một workspace (`.vr-workspace`), mỗi thao tác file nằm trong thư mục của nó.
- Hiện/ẩn file ẩn và file bị ignore; lộ file đang mở (`ctrl+k`).
- `ctrl+shift+s` tìm, `ctrl+shift+r` thay trong thư mục đang chọn (mới).
- `space space` mở Go to File giới hạn trong thư mục đang chọn (mới).
- Thư mục tài khoản AI không bao giờ hiện trong explorer (mới).

## Terminal
- Bảng terminal (``ctrl+` ``) nhiều tab, mọi phím tới shell; đổi vị trí (dưới/phải), đổi cỡ, toàn màn hình (`F11`).
- Cuộn ngược 10 000 dòng, chọn bằng chuột để copy, `ctrl+shift+v` để dán.
- `ctrl+click` mở liên kết: URL http/https, liên kết OSC 8 (hiện địa chỉ đích), `path:line` mở trong editor đúng dòng; kéo qua nhiều dòng vẫn mở đủ (mới).
- Rê chuột kèm `ctrl` thì gạch chân liên kết; liên kết có đích khác chữ hiển thị phải được hiện đích rồi mới mở (mới).
- Click một ô chỉ đổi focus, không chọn và không đụng clipboard (mới).
- Dán hoạt động cả khi đang bật bộ gõ vr-telex, kể cả ngay sau một từ gõ ở chế độ tiếng Việt (mới).
- Màu bảng theo theme (dark, light, synthwave, dracula).
- Thông báo, chuông và tab thoát hiển thị `[N]`.

## AI panel & tài khoản
- Cột AI (`f12`) cho claude, codex, gemini, aider, cursor-agent; nhiều phiên song song, mỗi phiên một thư mục.
- Khởi động phiên bằng `ctrl+f12`, nút `+`, `/ai`, hoặc nút `+ AI session`; New / Continue last / Choose earlier.
- `ctrl+f12` hỏi chọn thư mục gốc khi cửa sổ có nhiều thư mục; một thư mục thì không hỏi (mới).
- Thêm thư mục ngay trong bộ chọn (`+ Add folder…`), phiên cũ không bị dời khi workspace đổi.
- Nhiều tài khoản claude/codex chạy song song, mỗi tài khoản một thư mục cấu hình riêng; lịch sử hội thoại dùng chung.
- Mức dùng 5 giờ/tuần của tài khoản được cập nhật từ mọi phiên và mọi cửa sổ vr-ide, kèm nhãn `as of` khi số liệu cũ (mới).
- Menu chuột phải trên tab: xem usage, đổi tài khoản ngay, `Remove account…` (bỏ qua tài khoản đang được phiên khác dùng) (mới).
- Tự chuyển tài khoản khi chạm giới hạn, tiếp tục hội thoại bằng id; tối đa 3 lần mỗi 30 phút.
- Tự xóa ngữ cảnh (`/clear`) qua file hand-off khi đã dừng sạch hoặc ngữ cảnh sắp đầy; `shift+f6` để xóa ngay.
- Danh sách thay đổi của phiên (`f6`), giữ hoặc hoàn tác từng thay đổi (`f5` / `shift+f5`).
- Thông báo từ agent (chuông, thông báo desktop) kèm gợi ý chú ý trên taskbar.
- Cấp quyền đọc/sửa trong mọi thư mục workspace cho phiên claude cục bộ, thu lại ngay khi bỏ thư mục.
- `ctrl+click` liên kết trong phiên AI giống terminal (mới).
- Phím tắt Hang Up / I'm Back của plugin ai-dev-team.

## SSH/remote
- Một cửa sổ gồm LOCAL và nhiều máy chủ SSH, mỗi nơi một kết nối riêng.
- File, explorer, tìm kiếm, terminal và AI đi theo nơi đang hoạt động; sao chép giữa các nơi bị từ chối.
- Tính năng chỉ chạy cục bộ bị khóa trong nơi SSH; máy chủ gần đây; Forget SSH Target.
- Trên server chỉ cài một helper tĩnh dưới `~/.vr-ide-server`, kiểm tra bằng sha256, tự kết nối lại khi mất mạng.
- Liên kết trong terminal chạy `ssh` chỉ mở URL, không mở đường dẫn trên máy này (mới).

## Git
- Dấu thay đổi ở lề, nhánh hiện tại kèm `↑n ↓n` so với upstream.
- Blame ngay dòng (`git_inline_blame`) và cột blame (`shift+f2`).
- Hoạt động cả trong nơi SSH (dùng `git` của máy chủ).
- vr-ide chỉ đọc repo; stage, commit, push làm bằng git trong terminal.

## Disk Cleanup
- Liệt kê và dọn rác build: Docker (image treo, cache, container dừng), `target/` của Cargo, `node_modules`, cache Gradle/Go/pip/npm/pnpm/Yarn.
- Quét trước, chỉ xóa khi xác nhận; mỗi dòng có tuổi, dung lượng và lệnh sẽ chạy; thư mục không được dọn hiện `blocked`.
- Mỗi mục và tổng dòng hiện dung lượng sẽ giải phóng, "measuring…" khi đang đo (mới).
- `Clean all` (`c`) dọn mọi mục chọn được sau một hộp xác nhận có tổng dung lượng; mục có thể chứa dữ liệu được nêu riêng, có lựa chọn "Only the regenerable ones" (mới).
- Sau khi chạy hiện dung lượng thực sự đã giải phóng từng dòng và tổng, lỗi theo từng mục (mới).
- Chạy ưu tiên thấp, dừng ngay bằng `s`, ghi từng lệnh vào log trước khi chạy.

## Dev team/Monitor
- Đội AI (leader, developer, reviewer, QC, monitor) từ plugin ai-dev-team: `/team` hoặc `AI: Start Team`.
- Start Team trong tab claude thường biến chính tab đó thành leader (khởi động lại cùng hội thoại với `--resume`), không mở tab mới (mới).
- Bảng việc (Board) và tab Agent, lịch việc, worktree theo việc, gộp fast-forward có cổng, chuyển tài khoản cả đội khi chạm giới hạn.
- Monitor của vr-ide (bật/tắt bằng `Team: Monitor On/Off`): thông báo `Team monitor: ON/OFF` và nhãn `Monitor ON` trên thanh trạng thái (mới).
- Monitor tự quét, mô hình chỉ đọc đánh giá bản tóm tắt đã lọc; đề xuất sửa luật hiện dưới dạng diff do vr-ide tự dựng.
- Mỗi đề xuất văn bản được chấp nhận sẽ commit ngay vào một pull request cho mỗi lần chạy của đội (không push thẳng nhánh chính, không force push); `r` hoàn tác trên PR (mới).
- Không có quyền GitHub thì commit giữ cục bộ kèm lệnh `git push` / `gh pr create` để tự chạy (mới).
- Đề xuất đổi mã trở thành việc trên board; chế độ vắng mặt thuộc plugin, vr-ide chỉ gõ lệnh `/hangs-up`, `/iam-back`.

## Cấu hình
- `~/.config/vr-ide/settings.toml`, `keymap.toml`, `languages.toml`; lưu `settings.toml` thì font áp dụng ngay vào cửa sổ đang chạy.
- Mọi phím đều đổi được; danh sách lệnh đầy đủ trong `docs/keymap.md` và `docs/commands.md`.
- Theme dark, light, synthwave, dracula; giao diện tiếng Anh và tiếng Việt.
- Công cụ AI (`ai_tools`), tự chuyển tài khoản, tự xóa ngữ cảnh, cấp quyền workspace, thể loại dọn dẹp (`[cleanup]`) đều chỉnh được.

## An toàn
- Lưu file nguyên tử, không bao giờ ghi đè bản của người khác khi file đổi trên đĩa; muốn ghi đè phải chọn rõ.
- Xóa trong explorer đi vào thùng rác; copy, di chuyển, đổi tên không ghi đè mục có sẵn.
- Khôi phục văn bản chưa lưu sau khi crash hoặc khi chọn Discard (`~/.local/state/vr-ide/recovery`).
- Thư mục tài khoản AI (đăng nhập) bị chặn khỏi mở file, Go to File, tìm kiếm, explorer và liên kết, kể cả khi workspace chứa thư mục trạng thái của vr-ide (mới).
- Liên kết chỉ mở http, https và file trong workspace; ký tự điều khiển/ký tự vô hình bị từ chối; URL chạy bằng `xdg-open` không qua shell (mới).
- Cài đặt từ release kiểm tra chữ ký và SHA-256 trước khi dùng `sudo`.
- Hạn chế đã biết: kiểm tra thư mục tài khoản theo đường dẫn, bind mount sang chỗ khác không nhận ra; LSP chưa có.
