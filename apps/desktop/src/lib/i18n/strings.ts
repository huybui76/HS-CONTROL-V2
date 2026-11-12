/**
 * UI text, in Vietnamese (the default) and English.
 *
 * Every visible string goes through `t()`. The two locales are typed against one interface,
 * so adding a key to `vi` and forgetting it in `en` is a compile error rather than a blank
 * label on a dark stage.
 *
 * Holding the text here rather than in components also means the strings can be checked
 * (see `i18n.test.ts`) for the things that break a control surface: a missing key, a label
 * with no wording, or a translated string that dropped a placeholder.
 */

export type Locale = 'vi' | 'en';

export interface Strings {
  // Status bar
  'app.untitled': string;
  'app.unsaved': string;
  'app.fps': string;
  'status.resolume': string;
  'status.resolumeTitle': string;
  'status.ltc': string;
  'status.ltcOff': string;
  'status.ltcNoSignal': string;
  'status.ltcFreewheel': string;
  'status.ltcLocked': string;
  'status.audio': string;
  'status.audioNone': string;
  'status.audioError': string;
  'status.backup': string;
  'status.backupOff': string;
  'status.backupActive': string;
  'status.backupFollowing': string;
  'status.backupConflict': string;
  'status.language': string;

  // Transport
  'transport.toolbar': string;
  'transport.return': string;
  'transport.play': string;
  'transport.pause': string;
  'transport.stop': string;
  'transport.nextCue': string;
  'transport.autoTrigger': string;
  'transport.autoTriggerTitle': string;
  'transport.rec': string;
  'transport.stopRec': string;
  'transport.ltc': string;
  'transport.ltcTitle': string;
  'transport.fps': string;
  'transport.offset': string;
  'transport.offsetTitle': string;
  'transport.zoomOut': string;
  'transport.zoomIn': string;
  'transport.fit': string;
  'transport.mini': string;
  'transport.miniTitle': string;

  // Clocks
  'clock.current': string;
  'clock.ltcIn': string;
  'clock.next': string;
  'clock.remaining': string;
  'clock.noLtc': string;

  // Sidebar
  'side.cues': string;
  'side.music': string;
  'side.search': string;
  'side.searchPlaceholder': string;
  'side.noFolders': string;
  'side.noCues': string;
  'side.noMatch': string;
  'side.dropMusic': string;
  'side.dropMusicHint': string;
  'side.import': string;
  'side.emptyImport': string;
  'side.untitledCue': string;
  'side.addToLane': string;
  'side.dragHint': string;
  'side.songCount': string;
  'side.usesCount': string;
  'side.unused': string;
  'side.dragToTimeline': string;
  'side.noCuesInSong': string;
  'side.colorSong': string;
  'side.deleteCueDef': string;
  'side.deleteCueDefConfirm': string;
  'side.deleteSongConfirm': string;
  'side.placeHere': string;
  'side.library': string;
  'side.addMusic': string;
  'side.importHint': string;
  'side.audition': string;
  'side.auditionPause': string;
  'side.auditionLoop': string;
  'side.auditionSpeed': string;
  'side.auditionFailed': string;
  'side.sortName': string;
  'side.sortLength': string;
  'side.sortSize': string;
  'side.deleteAsset': string;
  'side.deleteAssetConfirm': string;
  'side.deleteAssetUnused': string;
  'side.usedInSongs': string;

  // Timeline
  'timeline.empty': string;
  'timeline.addCue': string;
  'timeline.split': string;
  'timeline.noSelection': string;
  'timeline.zoomHint': string;

  // Inspector
  'insp.title': string;
  'insp.empty': string;
  'insp.name': string;
  'insp.start': string;
  'insp.length': string;
  'insp.mode': string;
  'insp.mode.trigger': string;
  'insp.mode.piano': string;
  'insp.mode.float': string;
  'insp.address': string;
  'insp.addressPlaceholder': string;
  'insp.fromOsc': string;
  'insp.fromOscTitle': string;
  'insp.chase': string;
  'insp.chaseOff': string;
  'insp.targets': string;
  'insp.targetAll': string;
  'insp.targetOnly': string;
  'insp.muted': string;
  'insp.colour': string;
  'insp.note': string;
  'insp.midi': string;
  'insp.midiNone': string;
  'insp.learn': string;
  'insp.relearn': string;
  'insp.clearMidi': string;
  'insp.curve': string;
  'insp.interp': string;
  'insp.interp.linear': string;
  'insp.interp.hold': string;
  'insp.interp.ease': string;
  'insp.keyframes': string;
  'insp.addKey': string;
  'insp.duplicate': string;
  'insp.delete': string;
  'insp.warn.noAddress': string;
  'insp.warn.emptyCurve': string;
  'insp.warn.muted': string;
  'insp.warn.noTarget': string;
  'insp.warn.badAddress': string;
  'insp.earlier': string;
  'insp.later': string;
  'insp.value': string;
  'insp.outputCounters': string;
  'insp.ltcFrames': string;
  'insp.defaultDevice': string;
  'right.oscReceived': string;
  'insp.learning': string;
  'insp.learningHint': string;

  // Right panel
  'right.outputs': string;
  'right.outputName': string;
  'right.outputHost': string;
  'right.outputPort': string;
  'right.outputEnabled': string;
  'right.addOutput': string;
  'right.removeOutput': string;
  'right.outputReady': string;
  'right.outputDisabled': string;
  'right.outputUnavailable': string;
  'right.noOutputs': string;
  'right.oscIn': string;
  'right.oscPort': string;
  'right.oscRetry': string;
  'right.remote': string;
  'right.remoteOff': string;
  'right.remoteNoAddress': string;
  'right.remoteWarning': string;
  'right.remoteOn': string;
  'right.remoteOffButton': string;
  'right.remoteClients': string;
  'right.remotePin': string;
  'right.remotePort': string;
  'right.remotePinHint': string;
  'right.remoteError': string;
  'right.remoteMdns': string;
  'right.remoteOpen': string;
  'right.backup': string;
  'right.backupOff': string;
  'right.backupActive': string;
  'right.save': string;
  'right.saveAs': string;
  'right.open': string;
  'right.recover': string;
  'right.new': string;
  'right.autosaves': string;
  'right.noAutosaves': string;
  'right.problems': string;
  'right.noProblems': string;
  'right.automation': string;
  'right.lan': string;
  'right.lanOff': string;
  'right.lanOn': string;
  'right.lanRole': string;
  'right.lanMain': string;
  'right.lanBackup': string;
  'right.lanName': string;
  'right.lanGroup': string;
  'right.lanPriority': string;
  'right.lanTakeover': string;
  'right.lanFollow': string;
  'right.lanMaySend': string;
  'right.lanQuiet': string;
  'right.lanClaim': string;
  'right.lanClaimTitle': string;
  'right.lanPeers': string;
  'right.lanNoPeers': string;
  'right.lanDecision.active': string;
  'right.lanDecision.following': string;
  'right.lanDecision.taken_over': string;
  'right.lanDecision.standby': string;
  'right.lanProjectDiffers': string;
  'right.lanError': string;
  'right.lanSilence': string;
  'right.ltcChannel': string;
  'right.ltcDevice': string;
  'right.assets': string;
  'right.noAssets': string;
  'right.assetUsed': string;
  'right.midi': string;
  'right.midiNone': string;
  'right.midiOpen': string;
  'right.midiClosed': string;

  // OSC learn picker
  'learn.title': string;
  'learn.waiting': string;
  'learn.none': string;
  'learn.cancel': string;
  'learn.pick': string;
  'learn.hint': string;

  // Shortcuts / footer
  'hint.shortcuts': string;
  'hint.version': string;

  // Common
  'common.on': string;
  'common.off': string;
  'common.close': string;
  'common.cancel': string;
  'common.ok': string;
  'common.error': string;
  'common.saved': string;
  'common.opened': string;
  'common.notInBrowser': string;
  'common.turnOff': string;
  'common.turnOn': string;
  'common.add': string;
  'common.remove': string;
  'common.send': string;
  'common.check': string;
  'common.none': string;

  // Menu bar
  'menu.file': string;
  'menu.edit': string;
  'menu.view': string;
  'menu.window': string;
  'menu.help': string;
  'menu.language': string;
  'menu.newFile': string;
  'menu.openFile': string;
  'menu.save': string;
  'menu.saveAs': string;
  'menu.deleteFolder': string;
  'menu.quit': string;
  'menu.undo': string;
  'menu.redo': string;
  'menu.cutClip': string;
  'menu.copyClip': string;
  'menu.pasteAtPlayhead': string;
  'menu.deleteClip': string;
  'menu.theme': string;
  'menu.ltcSettings': string;
  'menu.fullscreen': string;
  'menu.ltcWaveform': string;
  'menu.oscMonitor': string;
  'menu.oscAddresses': string;
  'menu.webRemote': string;
  'menu.backup': string;
  'menu.minimise': string;
  'menu.maximise': string;
  'menu.centre': string;
  'menu.tileScreen': string;
  'menu.miniPanel': string;
  'menu.projectCues': string;
  'menu.shortcuts': string;
  'menu.licences': string;
  'menu.about': string;
  'menu.languageVi': string;
  'menu.languageEn': string;

  // Transport strip
  'strip.autoTriggerOn': string;
  'strip.autoTriggerOff': string;
  'strip.ltcOn': string;
  'strip.ltcOff': string;
  'strip.noSignal': string;
  'strip.offset': string;
  'strip.selectTool': string;
  'strip.bladeTool': string;
  'strip.small': string;
  'strip.zoom': string;
  'strip.laneHeight': string;
  'strip.volume': string;
  'strip.monitors': string;
  'strip.miniPanel': string;
  'strip.collapse': string;

  // Sidebar
  'side.songs': string;
  'side.saveTab': string;
  'side.openTab': string;
  'side.addCue': string;
  'side.addSong': string;
  'side.folderSettings': string;
  'side.delete': string;
  'side.offset': string;
  'side.cueCount': string;
  'side.noAddress': string;
  'side.folderCues': string;

  // Timeline header and toolbar
  'timeline.main': string;
  'timeline.addVideo': string;
  'timeline.addAudio': string;
  'timeline.addRec': string;
  'timeline.follow': string;
  'timeline.select': string;
  'timeline.snap': string;
  'timeline.edit': string;
  'timeline.copy': string;
  'timeline.cut': string;
  'timeline.paste': string;
  'timeline.hide': string;
  'timeline.delete': string;
  'timeline.deselect': string;
  'timeline.selected': string;
  'timeline.stats': string;
  'timeline.locked': string;
  'timeline.removeLane': string;

  // Inspector
  'insp.playNow': string;
  'insp.args': string;
  'insp.hideClip': string;
  'insp.mode.triggerShort': string;
  'insp.mode.pianoShort': string;
  'insp.mode.floatShort': string;

  // Right panel tabs
  'right.tabOsc': string;
  'right.tabLan': string;
  'right.tabRec': string;
  'right.tabMidi': string;
  'right.tabOther': string;
  'right.verified': string;
  'right.listenPort': string;
  'right.enableOsc': string;
  'right.hostIp': string;
  'right.port': string;
  'right.connected': string;
  'right.findResolume': string;
  'right.probe': string;
  'right.probeHint': string;
  'right.nothingSent': string;
  'right.testSend': string;
  'right.receivedToCue': string;
  'right.dedupe': string;
  'right.allToCue': string;
  'right.recLane': string;
  'right.recMode': string;
  'right.recOverdub': string;
  'right.recReplace': string;
  'right.recWindow': string;
  'right.startRec': string;
  'right.stopRec': string;
  'right.midiIn': string;
  'right.midiOut': string;
  'right.bindings': string;
  'right.midiRefresh': string;
  'right.midiLearnHint': string;
  'right.autosaveLatest': string;
  'right.assetsCount': string;
  'right.oscAddresses': string;
}

const vi: Strings = {
  'app.untitled': 'Chưa đặt tên',
  'app.unsaved': 'Có thay đổi chưa lưu',
  'app.fps': 'fps',
  'status.resolume': 'RES {alive}/{known}',
  'status.resolumeTitle': 'Resolume OSC',
  'status.ltc': 'LTC {state}',
  'status.ltcOff': 'tắt',
  'status.ltcNoSignal': 'mất tín hiệu',
  'status.ltcFreewheel': 'chạy quán tính',
  'status.ltcLocked': 'đã bám',
  'status.audio': '{device}',
  'status.audioNone': 'không có audio',
  'status.audioError': 'lỗi audio',
  'status.backup': 'Backup {state}',
  'status.backupOff': 'tắt',
  'status.backupActive': 'đang chạy',
  'status.backupFollowing': 'đang theo máy chính',
  'status.backupConflict': 'xung đột',
  'status.language': 'Ngôn ngữ',

  'transport.toolbar': 'Transport',
  'transport.return': 'Về đầu (Enter)',
  'transport.play': 'Phát (Space)',
  'transport.pause': 'Tạm dừng (Space)',
  'transport.stop': 'Dừng và về đầu',
  'transport.nextCue': 'Tới cue kế (T)',
  'transport.autoTrigger': 'Auto',
  'transport.autoTriggerTitle': 'Tự nhảy transport khi bắn cue',
  'transport.rec': 'REC',
  'transport.stopRec': 'Dừng ghi MIDI',
  'transport.ltc': 'LTC',
  'transport.ltcTitle': 'Bám timecode LTC vào',
  'transport.fps': 'FPS',
  'transport.offset': 'Offset',
  'transport.offsetTitle': 'Bù giờ bắt đầu của folder so với picture',
  'transport.zoomOut': 'Thu nhỏ',
  'transport.zoomIn': 'Phóng to',
  'transport.fit': 'Vừa khung',
  'transport.mini': 'Mini',
  'transport.miniTitle': 'Mở cửa sổ mini luôn nổi',

  'clock.current': 'HIỆN TẠI',
  'clock.ltcIn': 'LTC vào',
  'clock.next': 'NEXT',
  'clock.remaining': 'CÒN LẠI',
  'clock.noLtc': '--:--:--:--',

  'side.cues': 'Cue',
  'side.music': 'Nhạc',
  'side.search': 'Tìm cue',
  'side.searchPlaceholder': 'Tìm theo tên hoặc địa chỉ…',
  'side.noFolders': 'Chưa có folder nào.',
  'side.noCues': 'Folder này chưa có cue.',
  'side.noMatch': 'Không có cue nào khớp.',
  'side.dropMusic': 'Thả file nhạc vào đây',
  'side.dropMusicHint': 'File được lưu trong bundle của project, không liên kết ngoài.',
  'side.import': 'Nhập file…',
  'side.emptyImport': 'Chưa có file nhạc nào.',
  'side.untitledCue': 'Cue chưa đặt tên',
  'side.addToLane': 'Thêm vào lane',
  'side.dragHint': 'Kéo để đổi thứ tự cue.',
  'side.songCount': '{n} bài',
  'side.usesCount': '×{n}',
  'side.unused': 'chưa đặt',
  'side.dragToTimeline': 'Kéo cue xuống timeline để đặt',
  'side.noCuesInSong': 'Bài này chưa có cue.',
  'side.colorSong': 'Đổi màu bài',
  'side.deleteCueDef': 'Xoá cue này',
  'side.deleteCueDefConfirm':
    'Xoá cue "{name}" và mọi lần đặt của nó ở tất cả các bài? Không hoàn tác được bằng một lần bấm.',
  'side.deleteSongConfirm':
    'Xoá bài "{name}" cùng toàn bộ cue, timeline và clip của nó? Không hoàn tác được bằng một lần bấm.',
  'side.placeHere': 'Đặt vào timeline tại đây',
  'side.library': 'Bài hát',
  'side.addMusic': 'Thêm nhạc hoặc kéo vào',
  'side.importHint': 'MP3 · WAV · FLAC · M4A · AIFF',
  'side.audition': 'Nghe thử',
  'side.auditionPause': 'Tạm dừng',
  'side.auditionLoop': 'Lặp lại',
  'side.auditionSpeed': 'Tốc độ phát',
  'side.auditionFailed': 'Không nghe thử được',
  'side.sortName': 'Sắp xếp theo tên',
  'side.sortLength': 'Sắp xếp theo thời lượng',
  'side.sortSize': 'Sắp xếp theo dung lượng',
  'side.deleteAsset': 'Xoá file nhạc',
  'side.deleteAssetConfirm':
    'Xoá "{name}" khỏi thư viện và xoá mọi clip dùng nó ở {songs} bài?',
  'side.deleteAssetUnused': 'Xoá "{name}" khỏi thư viện?',
  'side.usedInSongs': '{n} bài',

  'timeline.empty': 'Chọn một folder để xem timeline.',
  'timeline.addCue': 'Thêm cue',
  'timeline.split': 'Cắt tại playhead (S)',
  'timeline.noSelection': 'Chọn cue trước.',
  'timeline.zoomHint': 'Cuộn để di chuyển · ⌘/Ctrl + cuộn để zoom',

  'insp.title': 'Thuộc tính cue',
  'insp.empty': 'Chọn một cue để sửa.',
  'insp.name': 'Tên',
  'insp.start': 'Bắt đầu',
  'insp.length': 'Độ dài',
  'insp.mode': 'Chế độ',
  'insp.mode.trigger': 'trigger',
  'insp.mode.piano': 'piano',
  'insp.mode.float': 'float',
  'insp.address': 'Địa chỉ OSC',
  'insp.addressPlaceholder': '/composition/layers/1/clips/1/connect',
  'insp.fromOsc': 'Chọn từ OSC',
  'insp.fromOscTitle': 'Gán địa chỉ bằng cách vặn/toggle control trong Resolume',
  'insp.chase': 'SMPTE chase — độ dài video',
  'insp.chaseOff': 'tắt',
  'insp.targets': 'Đích OSC',
  'insp.targetAll': 'Tất cả output đang bật',
  'insp.targetOnly': 'Chỉ các output đã chọn',
  'insp.muted': 'Tắt tiếng',
  'insp.colour': 'Màu',
  'insp.note': 'Ghi chú',
  'insp.midi': 'MIDI',
  'insp.midiNone': 'chưa gán',
  'insp.learn': 'Học',
  'insp.relearn': 'Học lại',
  'insp.clearMidi': 'Bỏ gán',
  'insp.curve': 'Đường cong',
  'insp.interp': 'Nội suy',
  'insp.interp.linear': 'tuyến tính',
  'insp.interp.hold': 'giữ',
  'insp.interp.ease': 'mượt',
  'insp.keyframes': 'Keyframe',
  'insp.addKey': 'Thêm keyframe',
  'insp.duplicate': 'Nhân bản',
  'insp.delete': 'Xoá',
  'insp.warn.noAddress': 'Cue này chưa có địa chỉ OSC.',
  'insp.warn.emptyCurve': 'Cue Float cần ít nhất một keyframe.',
  'insp.warn.muted': 'Đang tắt tiếng: cue không gửi gì.',
  'insp.warn.noTarget': 'Không có đích OSC nào đang bật.',
  'insp.warn.badAddress': 'Địa chỉ OSC không hợp lệ.',
  'insp.earlier': 'Sớm 1 frame',
  'insp.later': 'Muộn 1 frame',
  'insp.value': 'Giá trị {n}',
  'insp.outputCounters': 'đã gửi {sent} · lỗi {errors}',
  'insp.ltcFrames': 'frame LTC: {n}',
  'insp.defaultDevice': 'mặc định',
  'right.oscReceived': 'đã nhận {n}',
  'insp.learning': 'Đang chờ phím MIDI…',
  'insp.learningHint': 'Bấm pad hoặc vặn knob để gán. Esc để huỷ.',

  'right.outputs': 'OSC output',
  'right.outputName': 'Tên',
  'right.outputHost': 'Host',
  'right.outputPort': 'Cổng',
  'right.outputEnabled': 'Bật',
  'right.addOutput': 'Thêm output',
  'right.removeOutput': 'Xoá output',
  'right.outputReady': 'sẵn sàng',
  'right.outputDisabled': 'đang tắt',
  'right.outputUnavailable': 'không mở được',
  'right.noOutputs': 'Chưa cấu hình output nào.',
  'right.oscIn': 'OSC vào',
  'right.oscPort': 'Cổng nghe',
  'right.oscRetry': 'Thử lại',
  'right.remote': 'Web remote',
  'right.remoteOff': 'Web remote đang tắt.',
  'right.remoteNoAddress': 'Không tìm thấy địa chỉ mạng LAN.',
  'right.remoteWarning': 'Server không mã hoá; chỉ dùng trong LAN tin cậy.',
  'right.remoteOn': 'Bật web remote',
  'right.remoteOffButton': 'Tắt web remote',
  'right.remoteClients': '{n} thiết bị đang mở',
  'right.remotePin': 'Mã PIN (4–6 số)',
  'right.remotePort': 'Cổng remote',
  'right.remotePinHint': 'Để trống nếu không cần PIN. Review không bao giờ cần PIN.',
  'right.remoteError': 'Không mở được server',
  'right.remoteMdns': 'Tên mDNS: {name}',
  'right.remoteOpen': 'Mở trang remote',
  'right.backup': 'Backup',
  'right.backupOff': 'Đang tắt.',
  'right.backupActive': 'Autosave đang chạy.',
  'right.save': 'Lưu project (⌘S)',
  'right.saveAs': 'Lưu thành…',
  'right.open': 'Mở…',
  'right.recover': 'Khôi phục autosave',
  'right.new': 'Project mới',
  'right.autosaves': 'Autosave gần nhất',
  'right.noAutosaves': 'Chưa có autosave.',
  'right.problems': 'Lỗi cấu hình',
  'right.noProblems': 'Không có lỗi cấu hình.',
  'right.automation': 'Timecode & automation',
  'right.lan': 'Show LAN (backup)',
  'right.lanOff': 'Backup đang tắt.',
  'right.lanOn': 'Bật backup',
  'right.lanRole': 'Vai trò',
  'right.lanMain': 'Main — chạy show',
  'right.lanBackup': 'Backup — chạy theo',
  'right.lanName': 'Tên máy',
  'right.lanGroup': 'Nhóm',
  'right.lanPriority': 'Ưu tiên (nhỏ thắng)',
  'right.lanTakeover': 'Takeover sau (ms)',
  'right.lanFollow': 'Tải project từ main',
  'right.lanMaySend': 'Đang gửi OSC',
  'right.lanQuiet': 'Không gửi OSC',
  'right.lanClaim': 'Giành show',
  'right.lanClaimTitle': 'Lấy show về máy này (thao tác tay sau takeover)',
  'right.lanPeers': 'Máy khác',
  'right.lanNoPeers': 'Không nghe thấy máy nào.',
  'right.lanDecision.active': 'đang chạy',
  'right.lanDecision.following': 'đang theo main',
  'right.lanDecision.taken_over': 'đã takeover',
  'right.lanDecision.standby': 'đang chờ',
  'right.lanProjectDiffers': 'Project khác main',
  'right.lanError': 'Lỗi LAN',
  'right.lanSilence': 'im lặng {ms} ms',
  'right.ltcChannel': 'Kênh LTC',
  'right.ltcDevice': 'Thiết bị vào LTC',
  'right.assets': 'File nhạc',
  'right.noAssets': 'Chưa nhập file nào.',
  'right.assetUsed': 'đang dùng',
  'right.midi': 'MIDI vào',
  'right.midiNone': 'không dùng',
  'right.midiOpen': 'đã mở',
  'right.midiClosed': 'chưa mở',

  'learn.title': 'Chọn từ OSC',
  'learn.waiting': 'Đang chờ tín hiệu OSC…',
  'learn.none': 'Chưa nhận được địa chỉ nào.',
  'learn.cancel': 'Huỷ',
  'learn.pick': 'Gán',
  'learn.hint': 'Vặn hoặc bấm control trong Resolume; địa chỉ sẽ hiện ở đây.',

  'hint.shortcuts':
    'Space play/pause · Enter về đầu · ←/→ frame · S cắt · ⌘Z hoàn tác · ⌘S lưu',
  'hint.version': 'v{version}',

  'common.on': 'bật',
  'common.off': 'tắt',
  'common.close': 'Đóng',
  'common.cancel': 'Huỷ',
  'common.ok': 'Đồng ý',
  'common.error': 'Lỗi',
  'common.saved': 'Đã lưu {path}',
  'common.opened': 'Đã mở {path}',
  'common.notInBrowser': 'Chạy trong app desktop để dùng tính năng này.',
  'common.turnOff': 'Tắt',
  'common.turnOn': 'Bật',
  'common.add': 'Thêm',
  'common.remove': 'Xoá',
  'common.send': 'Gửi',
  'common.check': 'Kiểm tra',
  'common.none': 'không có',

  'menu.file': 'File',
  'menu.edit': 'Chỉnh sửa',
  'menu.view': 'Xem',
  'menu.window': 'Cửa sổ',
  'menu.help': 'Trợ giúp',
  'menu.language': 'Ngôn ngữ',
  'menu.newFile': 'File mới',
  'menu.openFile': 'Mở file...',
  'menu.save': 'Lưu',
  'menu.saveAs': 'Lưu thành...',
  'menu.deleteFolder': 'Xóa thư mục...',
  'menu.quit': 'Đóng ứng dụng',
  'menu.undo': 'Hoàn tác',
  'menu.redo': 'Làm lại',
  'menu.cutClip': 'Cắt clip',
  'menu.copyClip': 'Sao chép clip',
  'menu.pasteAtPlayhead': 'Dán clip tại playhead',
  'menu.deleteClip': 'Xóa clip',
  'menu.theme': 'Màu giao diện...',
  'menu.ltcSettings': 'Cài đặt LTC / SMPTE...',
  'menu.fullscreen': 'Vào chế độ toàn màn hình',
  'menu.ltcWaveform': 'Dạng sóng LTC',
  'menu.oscMonitor': 'Giám sát OSC',
  'menu.oscAddresses': 'Địa chỉ OSC',
  'menu.webRemote': 'Bảng Web Remote',
  'menu.backup': 'Backup (2–3 máy)...',
  'menu.minimise': 'Thu nhỏ',
  'menu.maximise': 'Phóng to / Tối đa hóa',
  'menu.centre': 'Căn giữa',
  'menu.tileScreen': 'Xếp toàn màn hình',
  'menu.miniPanel': 'Bảng điều khiển nhỏ (luôn trên cùng)',
  'menu.projectCues': 'Danh sách Cue chính',
  'menu.shortcuts': 'Phím tắt...',
  'menu.licences': 'Bản quyền...',
  'menu.about': 'Giới thiệu HS Control',
  'menu.languageVi': 'Tiếng Việt',
  'menu.languageEn': 'English',

  'strip.autoTriggerOn': 'AUTO TRIGGER BẬT',
  'strip.autoTriggerOff': 'AUTO TRIGGER TẮT',
  'strip.ltcOn': 'LTC BẬT',
  'strip.ltcOff': 'LTC TẮT',
  'strip.noSignal': 'KHÔNG TÍN HIỆU',
  'strip.offset': 'OFFSET',
  'strip.selectTool': 'Chọn',
  'strip.bladeTool': 'Cắt clip',
  'strip.small': 'SMALL',
  'strip.zoom': 'Thu phóng',
  'strip.laneHeight': 'Chiều cao lane',
  'strip.volume': 'Âm lượng',
  'strip.monitors': 'Màn hình phụ',
  'strip.miniPanel': 'Bảng nhỏ',
  'strip.collapse': 'Thu gọn thanh trên',

  'side.songs': 'Bài',
  'side.saveTab': 'Lưu',
  'side.openTab': 'Mở',
  'side.addCue': '+ Cue',
  'side.addSong': '+ Bài',
  'side.folderSettings': 'Thiết lập bài',
  'side.delete': 'Xóa',
  'side.offset': 'OFFSET',
  'side.cueCount': '{n} cue',
  'side.noAddress': 'chưa điền địa chỉ OSC',
  'side.folderCues': 'Cue trong bài',

  'timeline.main': 'CHÍNH',
  'timeline.addVideo': '+ V',
  'timeline.addAudio': '+ A',
  'timeline.addRec': '+ R',
  'timeline.follow': 'Follow',
  'timeline.select': 'Chọn',
  'timeline.snap': 'Bắt dính',
  'timeline.edit': 'Sửa',
  'timeline.copy': 'Sao chép',
  'timeline.cut': 'Cắt',
  'timeline.paste': 'Dán',
  'timeline.hide': 'Ẩn',
  'timeline.delete': 'Xóa',
  'timeline.deselect': 'Bỏ chọn',
  'timeline.selected': '{n} đã chọn',
  'timeline.stats': '{cues} cue · {lanes} lane',
  'timeline.locked': 'Khoá lane',
  'timeline.removeLane': 'Xoá lane',

  'insp.playNow': 'Phát ngay',
  'insp.args': 'THAM SỐ',
  'insp.hideClip': 'Ẩn clip',
  'insp.mode.triggerShort': 'Trigger',
  'insp.mode.pianoShort': 'Piano',
  'insp.mode.floatShort': 'Float',

  'right.tabOsc': 'OSC',
  'right.tabLan': 'LAN',
  'right.tabRec': 'GHI',
  'right.tabMidi': 'MIDI',
  'right.tabOther': 'KHÁC',
  'right.verified': '{n} xác thực',
  'right.listenPort': 'Cổng nghe',
  'right.enableOsc': 'Bật OSC',
  'right.hostIp': 'HOST / IP',
  'right.port': 'PORT',
  'right.connected': 'Kết nối',
  'right.findResolume': 'Tìm resolume',
  'right.probe': 'Kiểm tra',
  'right.probeHint': 'Bấm “Kiểm tra” để xác thực Resolume.',
  'right.nothingSent': 'Chưa gửi gói nào',
  'right.testSend': 'GỬI THỬ',
  'right.receivedToCue': 'OSC ĐÃ NHẬN — TẠO CUE',
  'right.dedupe': 'Dọn trùng',
  'right.allToCue': 'Tất cả → Cue',
  'right.recLane': 'Ghi vào lane',
  'right.recMode': 'Chế độ',
  'right.recOverdub': 'Ghi thêm',
  'right.recReplace': 'Ghi đè',
  'right.recWindow': 'Cửa sổ OSC',
  'right.startRec': 'Bắt đầu ghi',
  'right.stopRec': 'Dừng ghi',
  'right.midiIn': 'Cổng vào',
  'right.midiOut': 'Cổng ra',
  'right.bindings': '{n} binding',
  'right.midiRefresh': 'Làm mới',
  'right.midiLearnHint': 'Bấm Learn rồi chạm nút trên controller để gán cho cue đang chọn.',
  'right.autosaveLatest': 'Bản gần nhất',
  'right.assetsCount': '{n} file',
  'right.oscAddresses': 'ĐỊA CHỈ OSC',
};

const en: Strings = {
  'app.untitled': 'Untitled',
  'app.unsaved': 'Unsaved changes',
  'app.fps': 'fps',
  'status.resolume': 'RES {alive}/{known}',
  'status.resolumeTitle': 'Resolume OSC',
  'status.ltc': 'LTC {state}',
  'status.ltcOff': 'off',
  'status.ltcNoSignal': 'no signal',
  'status.ltcFreewheel': 'freewheel',
  'status.ltcLocked': 'locked',
  'status.audio': '{device}',
  'status.audioNone': 'no audio',
  'status.audioError': 'audio error',
  'status.backup': 'Backup {state}',
  'status.backupOff': 'off',
  'status.backupActive': 'running',
  'status.backupFollowing': 'following the main machine',
  'status.backupConflict': 'conflict',
  'status.language': 'Language',

  'transport.toolbar': 'Transport',
  'transport.return': 'Return to start (Enter)',
  'transport.play': 'Play (Space)',
  'transport.pause': 'Pause (Space)',
  'transport.stop': 'Stop and return to the start',
  'transport.nextCue': 'Next cue (T)',
  'transport.autoTrigger': 'Auto',
  'transport.autoTriggerTitle': 'Move the transport when a cue fires',
  'transport.rec': 'REC',
  'transport.stopRec': 'Stop MIDI recording',
  'transport.ltc': 'LTC',
  'transport.ltcTitle': 'Follow incoming LTC timecode',
  'transport.fps': 'FPS',
  'transport.offset': 'Offset',
  'transport.offsetTitle': "Offset the folder start against picture",
  'transport.zoomOut': 'Zoom out',
  'transport.zoomIn': 'Zoom in',
  'transport.fit': 'Fit',
  'transport.mini': 'Mini',
  'transport.miniTitle': 'Open the always-on-top mini window',

  'clock.current': 'CURRENT',
  'clock.ltcIn': 'LTC in',
  'clock.next': 'NEXT',
  'clock.remaining': 'REMAINING',
  'clock.noLtc': '--:--:--:--',

  'side.cues': 'Cues',
  'side.music': 'Music',
  'side.search': 'Search cues',
  'side.searchPlaceholder': 'Search name or address…',
  'side.noFolders': 'No folders yet.',
  'side.noCues': 'This folder has no cues.',
  'side.noMatch': 'No cues match.',
  'side.dropMusic': 'Drop audio files here',
  'side.dropMusicHint': 'Files are stored in the project bundle, never linked.',
  'side.import': 'Import…',
  'side.emptyImport': 'No audio files yet.',
  'side.untitledCue': 'Untitled cue',
  'side.addToLane': 'Add to lane',
  'side.dragHint': 'Drag to reorder cues.',
  'side.songCount': '{n} songs',
  'side.usesCount': '×{n}',
  'side.unused': 'not placed',
  'side.dragToTimeline': 'Drag a cue onto the timeline to place it',
  'side.noCuesInSong': 'This song has no cues yet.',
  'side.colorSong': 'Change song colour',
  'side.deleteCueDef': 'Delete this cue',
  'side.deleteCueDefConfirm':
    'Delete cue "{name}" and every placement of it, in every song?',
  'side.deleteSongConfirm':
    'Delete song "{name}" with all its cues, timeline and clips?',
  'side.placeHere': 'Place on the timeline here',
  'side.library': 'Music',
  'side.addMusic': 'Add music or drop it here',
  'side.importHint': 'MP3 · WAV · FLAC · M4A · AIFF',
  'side.audition': 'Audition',
  'side.auditionPause': 'Pause',
  'side.auditionLoop': 'Loop',
  'side.auditionSpeed': 'Playback speed',
  'side.auditionFailed': 'Cannot audition',
  'side.sortName': 'Sort by name',
  'side.sortLength': 'Sort by length',
  'side.sortSize': 'Sort by size',
  'side.deleteAsset': 'Delete music file',
  'side.deleteAssetConfirm':
    'Delete "{name}" from the library and every clip using it, in {songs} songs?',
  'side.deleteAssetUnused': 'Delete "{name}" from the library?',
  'side.usedInSongs': '{n} songs',

  'timeline.empty': 'Select a folder to see its timeline.',
  'timeline.addCue': 'Add cue',
  'timeline.split': 'Split at playhead (S)',
  'timeline.noSelection': 'Select a cue first.',
  'timeline.zoomHint': 'Scroll to move · ⌘/Ctrl + scroll to zoom',

  'insp.title': 'Cue properties',
  'insp.empty': 'Select a cue to edit it.',
  'insp.name': 'Name',
  'insp.start': 'Start',
  'insp.length': 'Length',
  'insp.mode': 'Mode',
  'insp.mode.trigger': 'trigger',
  'insp.mode.piano': 'piano',
  'insp.mode.float': 'float',
  'insp.address': 'OSC address',
  'insp.addressPlaceholder': '/composition/layers/1/clips/1/connect',
  'insp.fromOsc': 'From OSC',
  'insp.fromOscTitle': 'Assign the address by moving a control in Resolume',
  'insp.chase': 'SMPTE chase — video length',
  'insp.chaseOff': 'off',
  'insp.targets': 'OSC targets',
  'insp.targetAll': 'All enabled outputs',
  'insp.targetOnly': 'Only the selected outputs',
  'insp.muted': 'Muted',
  'insp.colour': 'Colour',
  'insp.note': 'Note',
  'insp.midi': 'MIDI',
  'insp.midiNone': 'not bound',
  'insp.learn': 'Learn',
  'insp.relearn': 'Relearn',
  'insp.clearMidi': 'Clear',
  'insp.curve': 'Curve',
  'insp.interp': 'Interpolation',
  'insp.interp.linear': 'linear',
  'insp.interp.hold': 'hold',
  'insp.interp.ease': 'ease',
  'insp.keyframes': 'Keyframes',
  'insp.addKey': 'Add keyframe',
  'insp.duplicate': 'Duplicate',
  'insp.delete': 'Delete',
  'insp.warn.noAddress': 'This cue has no OSC address yet.',
  'insp.warn.emptyCurve': 'A Float cue needs at least one keyframe.',
  'insp.warn.muted': 'Muted: this cue sends nothing.',
  'insp.warn.noTarget': 'No OSC output is enabled.',
  'insp.warn.badAddress': 'The OSC address is not valid.',
  'insp.earlier': 'One frame earlier',
  'insp.later': 'One frame later',
  'insp.value': 'Value {n}',
  'insp.outputCounters': 'sent {sent} · errors {errors}',
  'insp.ltcFrames': 'LTC frames: {n}',
  'insp.defaultDevice': 'default',
  'right.oscReceived': 'received: {n}',
  'insp.learning': 'Waiting for a MIDI key…',
  'insp.learningHint': 'Press a pad or turn a knob to bind it. Esc cancels.',

  'right.outputs': 'OSC outputs',
  'right.outputName': 'Name',
  'right.outputHost': 'Host',
  'right.outputPort': 'Port',
  'right.outputEnabled': 'On',
  'right.addOutput': 'Add output',
  'right.removeOutput': 'Remove output',
  'right.outputReady': 'ready',
  'right.outputDisabled': 'disabled',
  'right.outputUnavailable': 'unavailable',
  'right.noOutputs': 'No output configured.',
  'right.oscIn': 'OSC in',
  'right.oscPort': 'Listen port',
  'right.oscRetry': 'Retry',
  'right.remote': 'Web remote',
  'right.remoteOff': 'The web remote is off.',
  'right.remoteNoAddress': 'No LAN address was found.',
  'right.remoteWarning': 'The server is not encrypted; use it on a trusted LAN only.',
  'right.remoteOn': 'Turn the web remote on',
  'right.remoteOffButton': 'Turn the web remote off',
  'right.remoteClients': '{n} device(s) connected',
  'right.remotePin': 'PIN (4–6 digits)',
  'right.remotePort': 'Remote port',
  'right.remotePinHint': 'Leave empty for no PIN. Review never needs one.',
  'right.remoteError': 'The server could not start',
  'right.remoteMdns': 'mDNS name: {name}',
  'right.remoteOpen': 'Open the remote page',
  'right.backup': 'Backup',
  'right.backupOff': 'Off.',
  'right.backupActive': 'Autosave is running.',
  'right.save': 'Save project (⌘S)',
  'right.saveAs': 'Save as…',
  'right.open': 'Open…',
  'right.recover': 'Recover autosave',
  'right.new': 'New project',
  'right.autosaves': 'Latest autosave',
  'right.noAutosaves': 'No autosave yet.',
  'right.problems': 'Configuration problems',
  'right.noProblems': 'No configuration problems.',
  'right.automation': 'Timecode & automation',
  'right.lan': 'Show LAN (backup)',
  'right.lanOff': 'Backup is off.',
  'right.lanOn': 'Turn backup on',
  'right.lanRole': 'Role',
  'right.lanMain': 'Main — runs the show',
  'right.lanBackup': 'Backup — follows',
  'right.lanName': 'Machine name',
  'right.lanGroup': 'Group',
  'right.lanPriority': 'Priority (low wins)',
  'right.lanTakeover': 'Take over after (ms)',
  'right.lanFollow': 'Download the project from the main',
  'right.lanMaySend': 'Sending OSC',
  'right.lanQuiet': 'Not sending OSC',
  'right.lanClaim': 'Claim the show',
  'right.lanClaimTitle': 'Take the show back on this machine (the manual step after a takeover)',
  'right.lanPeers': 'Other machines',
  'right.lanNoPeers': 'No machine has been heard.',
  'right.lanDecision.active': 'running',
  'right.lanDecision.following': 'following the main',
  'right.lanDecision.taken_over': 'taken over',
  'right.lanDecision.standby': 'standing by',
  'right.lanProjectDiffers': 'Project differs from the main',
  'right.lanError': 'LAN error',
  'right.lanSilence': 'silent {ms} ms',
  'right.ltcChannel': 'LTC channel',
  'right.ltcDevice': 'LTC input device',
  'right.assets': 'Audio files',
  'right.noAssets': 'Nothing imported yet.',
  'right.assetUsed': 'in use',
  'right.midi': 'MIDI in',
  'right.midiNone': 'none',
  'right.midiOpen': 'open',
  'right.midiClosed': 'closed',

  'learn.title': 'Pick from OSC',
  'learn.waiting': 'Waiting for OSC…',
  'learn.none': 'No address has arrived yet.',
  'learn.cancel': 'Cancel',
  'learn.pick': 'Assign',
  'learn.hint': 'Move a control in Resolume; the address appears here.',

  'hint.shortcuts':
    'Space play/pause · Enter to start · ←/→ frame · S split · ⌘Z undo · ⌘S save',
  'hint.version': 'v{version}',

  'common.on': 'on',
  'common.off': 'off',
  'common.close': 'Close',
  'common.cancel': 'Cancel',
  'common.ok': 'OK',
  'common.error': 'Error',
  'common.saved': 'Saved {path}',
  'common.opened': 'Opened {path}',
  'common.notInBrowser': 'Run the desktop app to use this.',
  'common.turnOff': 'Off',
  'common.turnOn': 'On',
  'common.add': 'Add',
  'common.remove': 'Remove',
  'common.send': 'Send',
  'common.check': 'Check',
  'common.none': 'none',

  'menu.file': 'File',
  'menu.edit': 'Edit',
  'menu.view': 'View',
  'menu.window': 'Window',
  'menu.help': 'Help',
  'menu.language': 'Language',
  'menu.newFile': 'New file',
  'menu.openFile': 'Open file…',
  'menu.save': 'Save',
  'menu.saveAs': 'Save as…',
  'menu.deleteFolder': 'Delete folder…',
  'menu.quit': 'Quit',
  'menu.undo': 'Undo',
  'menu.redo': 'Redo',
  'menu.cutClip': 'Cut clip',
  'menu.copyClip': 'Copy clip',
  'menu.pasteAtPlayhead': 'Paste clip at playhead',
  'menu.deleteClip': 'Delete clip',
  'menu.theme': 'Theme…',
  'menu.ltcSettings': 'LTC / SMPTE settings…',
  'menu.fullscreen': 'Enter full screen',
  'menu.ltcWaveform': 'LTC waveform',
  'menu.oscMonitor': 'OSC monitor',
  'menu.oscAddresses': 'OSC addresses',
  'menu.webRemote': 'Web remote',
  'menu.backup': 'Backup (2–3 machines)…',
  'menu.minimise': 'Minimise',
  'menu.maximise': 'Zoom / maximise',
  'menu.centre': 'Centre',
  'menu.tileScreen': 'Tile to screen',
  'menu.miniPanel': 'Mini panel (always on top)',
  'menu.projectCues': 'Main cue list',
  'menu.shortcuts': 'Keyboard shortcuts…',
  'menu.licences': 'Licences…',
  'menu.about': 'About HS Control',
  'menu.languageVi': 'Tiếng Việt',
  'menu.languageEn': 'English',

  'strip.autoTriggerOn': 'AUTO TRIGGER ON',
  'strip.autoTriggerOff': 'AUTO TRIGGER OFF',
  'strip.ltcOn': 'LTC ON',
  'strip.ltcOff': 'LTC OFF',
  'strip.noSignal': 'NO SIGNAL',
  'strip.offset': 'OFFSET',
  'strip.selectTool': 'Select',
  'strip.bladeTool': 'Blade',
  'strip.small': 'SMALL',
  'strip.zoom': 'Zoom',
  'strip.laneHeight': 'Lane height',
  'strip.volume': 'Volume',
  'strip.monitors': 'Monitors',
  'strip.miniPanel': 'Mini panel',
  'strip.collapse': 'Collapse the strip',

  'side.songs': 'Songs',
  'side.saveTab': 'Save',
  'side.openTab': 'Open',
  'side.addCue': '+ Cue',
  'side.addSong': '+ Song',
  'side.folderSettings': 'Song settings',
  'side.delete': 'Delete',
  'side.offset': 'OFFSET',
  'side.cueCount': '{n} cues',
  'side.noAddress': 'no OSC address yet',
  'side.folderCues': 'Cues in this song',

  'timeline.main': 'MAIN',
  'timeline.addVideo': '+ V',
  'timeline.addAudio': '+ A',
  'timeline.addRec': '+ R',
  'timeline.follow': 'Follow',
  'timeline.select': 'Select',
  'timeline.snap': 'Snap',
  'timeline.edit': 'Edit',
  'timeline.copy': 'Copy',
  'timeline.cut': 'Cut',
  'timeline.paste': 'Paste',
  'timeline.hide': 'Hide',
  'timeline.delete': 'Delete',
  'timeline.deselect': 'Deselect',
  'timeline.selected': '{n} selected',
  'timeline.stats': '{cues} cues · {lanes} lanes',
  'timeline.locked': 'Lock lane',
  'timeline.removeLane': 'Remove lane',

  'insp.playNow': 'Play now',
  'insp.args': 'ARGS',
  'insp.hideClip': 'Hide clip',
  'insp.mode.triggerShort': 'Trigger',
  'insp.mode.pianoShort': 'Piano',
  'insp.mode.floatShort': 'Float',

  'right.tabOsc': 'OSC',
  'right.tabLan': 'LAN',
  'right.tabRec': 'REC',
  'right.tabMidi': 'MIDI',
  'right.tabOther': 'OTHER',
  'right.verified': '{n} verified',
  'right.listenPort': 'Listen port',
  'right.enableOsc': 'Enable OSC',
  'right.hostIp': 'HOST / IP',
  'right.port': 'PORT',
  'right.connected': 'Connected',
  'right.findResolume': 'Find Resolume',
  'right.probe': 'Check',
  'right.probeHint': 'Press “Check” to verify Resolume.',
  'right.nothingSent': 'Nothing sent yet',
  'right.testSend': 'TEST SEND',
  'right.receivedToCue': 'RECEIVED OSC — MAKE CUES',
  'right.dedupe': 'Remove duplicates',
  'right.allToCue': 'All → Cues',
  'right.recLane': 'Record into lane',
  'right.recMode': 'Mode',
  'right.recOverdub': 'Overdub',
  'right.recReplace': 'Replace',
  'right.recWindow': 'OSC window',
  'right.startRec': 'Start recording',
  'right.stopRec': 'Stop recording',
  'right.midiIn': 'Input',
  'right.midiOut': 'Output',
  'right.bindings': '{n} bindings',
  'right.midiRefresh': 'Refresh',
  'right.midiLearnHint': 'Press Learn, then touch a controller control to bind it to the selected cue.',
  'right.autosaveLatest': 'Latest',
  'right.assetsCount': '{n} files',
  'right.oscAddresses': 'OSC ADDRESSES',
};

export const LOCALES: Record<Locale, Strings> = { vi, en };

export type StringKey = keyof Strings;

/** Replace `{name}` placeholders. Missing values are left as they are, so a mistake is
 *  visible rather than silently blank. */
export function format(template: string, values?: Record<string, string | number>): string {
  if (!values) return template;
  return template.replace(/\{(\w+)\}/g, (whole, key: string) =>
    key in values ? String(values[key]) : whole,
  );
}
