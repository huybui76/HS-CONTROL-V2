# Ngày diễn — danh sách kiểm tra

Trang này dành cho người vận hành máy show. Mỗi mục là một việc có thể làm trong vài phút,
và mỗi mục tồn tại vì đã từng có một buổi diễn hỏng vì nó.

## Trước khi đến venue

- [ ] **Mạng có dây, hoặc Wi-Fi riêng cho show.** Không dùng chung Wi-Fi với khách. Một mạng
      riêng, một router, không ai khác cắm vào.
- [ ] **OSC tới Resolume cùng máy thì dùng `127.0.0.1`.** Đi qua mạng nội bộ chỉ để nói chuyện
      với chính mình là thêm một chỗ có thể hỏng.
- [ ] **Đặt `latency_offset_ms` cho từng đích bằng selftest click-track**, không bằng cảm giác.
      Mỗi output có thể lệch vài ms; nhìn bằng mắt trên màn hình LED là quá muộn.
- [ ] **Bật backup trên máy thứ hai** và **rút cáp mạng của máy main** để thử. Làm việc này
      trước giờ show, không phải trong show.
- [ ] **Tắt cập nhật OS, sleep và thông báo** trên máy show. Một thông báo bật lên giữa cue
      không làm hỏng show, nhưng một bản cập nhật tự động thì có.

## Trên máy show, trước khi mở app

- [ ] Máy đã cắm điện, pin đầy, và **tắt sleep** (kể cả sleep khi gập nắp).
- [ ] Audio interface đã cắm và hiện trong Sound settings.
- [ ] Resolume đã mở, OSC input đã bật, đúng cổng.
- [ ] Nếu dùng LTC: cáp timecode đã vào đúng kênh, và nguồn LTC đang chạy.
- [ ] Nếu dùng MIDI: controller đã cắm và **không bị app khác giữ**.

## Chạy selftest

Mở app, panel bên phải, hoặc chạy từ terminal:

```sh
hs-selftest --out ~/Desktop/selftest.html \
  --audio-out "BlackHole 16ch" \
  --ltc-in "USB Audio" \
  --midi-in "APC mini mk2" \
  --osc 127.0.0.1:7001 \
  --autosave-dir ~/Library/Application\ Support/vn.hscontrol.app/autosave
```

Đọc những dòng đỏ. **Skipped không phải lỗi**: nếu bạn không dùng LTC thì mục LTC bị bỏ qua,
và đó là đúng. Chỉ dòng đỏ mới chặn.

Thêm `--strict` nếu muốn lệnh trả về mã lỗi khi có mục đỏ (dùng trong script kiểm tra trước show).
Mở file bằng trình duyệt; trang tự chứa, không cần mạng.

Lưu ý về OSC: UDP không có biên nhận. Mục OSC chỉ chứng minh gói đã rời máy và tên miền phân
giải được. Hãy nhìn log của Resolume để chắc nó đã tới.

## Trong show

- **`Space`** phát/dừng, **`Enter`** về đầu, **`T`** tới cue kế, **`S`** cắt cue đang chọn,
  **`⌘Z`** hoàn tác, **`⌘S`** lưu.
- **Auto** bật nghĩa là bắn cue sẽ nhảy transport tới cue đó. Tắt khi muốn bắn cue mà không
  di chuyển playhead.
- **Web remote**: panel phải hiện QR. Quét bằng điện thoại/iPad cùng mạng. Trang `/review`
  chỉ xem — dùng cho màn hình tin cậy, không bao giờ bắn được cue.
- **Backup**: máy thứ hai phải hiện "đang theo main". Nếu nó hiện "đã takeover" trong khi máy
  main vẫn chạy, **dừng lại và kiểm tra mạng** — hai máy cùng gửi OSC là lỗi tệ nhất có thể.

## Khi có sự cố

| Hiện tượng | Kiểm tra |
|---|---|
| Remote không mở được | Cùng mạng? Firewall? Panel phải có báo lỗi và cổng đang nghe. |
| Resolume không nhận cue | Địa chỉ OSC đúng? Output đang bật? `127.0.0.1` hay IP? |
| LTC hiện "mất tín hiệu" | Cáp, kênh, và nguồn timecode. Máy vẫn chạy tiếp từ vị trí cuối. |
| Backup tự nhảy sang "đã takeover" | Mạng main đứt. Nó tiếp tục từ vị trí dự đoán; bật lại main thì **không tự giành lại** — bấm "Giành show" khi đã sẵn sàng. |
| Hai máy cùng "đang gửi" | Mạng bị chia. Máy priority thấp tự dừng trong một chu kỳ beacon. Nếu vẫn còn, rút mạng một máy. |

## Sau show

- Lưu project (`⌘S`) — bundle chứa cả file nhạc, nên copy một file là đủ.
- Autosave giữ 5 bản gần nhất; nếu cần khôi phục, panel phải có nút "Khôi phục autosave".
- Ghi lại offset đã dùng cho từng đích; venue sau có thể khác.
