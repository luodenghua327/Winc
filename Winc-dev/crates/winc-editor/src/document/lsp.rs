//! 文档的语言服务器状态，在同一处捕获编辑和移动诊断。

mod diagnostics;

use std::cell::OnceCell;
use std::ops::Range;

use ropey::Rope;
use winc_lsp::{Change, Diagnostic, DocumentChanges, PositionEncoding, Severity, SyncKind};

use super::Document;
use super::edits::ByteEdit;
use diagnostics::Diagnostics;

/// 已接入语言服务器的文档同步状态。未接入的文档不分配此状态。
pub(crate) struct Attached {
    /// 服务器协商的位置编码。
    encoding: PositionEncoding,
    /// 服务器接受的文本变更同步方式。
    sync: SyncKind,
    /// 尚未取走的增量改动，按实际编辑顺序排列。
    pending: Vec<Change>,
    /// 下次取走改动时是否返回当前全文。
    full: bool,
    /// 按当前文本中的字符位置查询的诊断。
    diagnostics: Diagnostics,
    /// 错误和警告起点所在的行，首次查询时由 `diagnostics` 计算；诊断更新或行的划分改变时清空。
    problems: OnceCell<ProblemLines>,
}

/// 错误和警告起点所在的行（从 0 起），每组升序且不重复。
///
/// 同一行既有错误又有警告时只计入错误；未标明级别的诊断按警告计入，信息和提示级诊断不计入。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProblemLines {
    /// 有错误的行。
    pub errors: Vec<usize>,
    /// 有警告、没有错误的行。
    pub warnings: Vec<usize>,
}

impl ProblemLines {
    /// 由按起点排序的诊断及其字符范围统计各行最严重的级别。
    fn collect<'a>(
        text: &Rope,
        items: impl Iterator<Item = (Range<usize>, &'a Diagnostic)>,
    ) -> Self {
        let mut lines = Self::default();
        let mut current: Option<(usize, bool)> = None;
        for (range, item) in items {
            let error = match item.severity {
                Some(Severity::Error) => true,
                Some(Severity::Warning) | None => false,
                Some(Severity::Information | Severity::Hint) => continue,
            };
            let line = text.char_to_line(range.start.min(text.len_chars()));
            current = match current {
                Some((at, worst)) if at == line => Some((at, worst || error)),
                Some(done) => {
                    lines.push(done);
                    Some((line, error))
                }
                None => Some((line, error)),
            };
        }
        if let Some(done) = current {
            lines.push(done);
        }
        lines
    }

    /// 将一行按是否有错误加入对应的分组。
    fn push(&mut self, (line, error): (usize, bool)) {
        if error {
            self.errors.push(line);
        } else {
            self.warnings.push(line);
        }
    }
}

impl Attached {
    /// 按修改前的文本记录一处改动，并调整诊断端点。
    ///
    /// 任一协议端点无法表示时，舍弃尚未发送的增量改动，下一次改为发送全文。
    pub(crate) fn edit(
        &mut self,
        text: Option<&Rope>,
        start: usize,
        removed: usize,
        inserted: &str,
    ) {
        if removed == 0 && inserted.is_empty() {
            return;
        }
        let end = start + removed;
        if self.sync == SyncKind::Full {
            self.full = true;
        } else if self.sync == SyncKind::Incremental && !self.full {
            let range = text.and_then(|text| {
                let start = self.encoding.position(text, start)?;
                let end = if removed == 0 {
                    start
                } else {
                    self.encoding.position(text, end)?
                };
                Some(winc_lsp::Range { start, end })
            });
            if let Some(range) = range {
                self.pending.push(Change {
                    range,
                    text: inserted.to_owned(),
                });
            } else {
                // 协议位置不能表示 CRLF 中间的字符边界。
                self.pending.clear();
                self.full = true;
            }
        }
        // 诊断起点只在行内移动时，所在的行不变，不必重新统计。CR 与 LF 相邻时合并为一个换行，
        // 因此修改紧接 CR 之后的位置同样可能改变行的划分。
        let lines_changed = inserted.contains(['\n', '\r'])
            || text.is_none_or(|text| {
                let line = |at: usize| text.char_to_line(at.min(text.len_chars()));
                line(start) != line(end)
                    || start.checked_sub(1).and_then(|at| text.get_char(at)) == Some('\r')
            });
        if lines_changed {
            self.problems.take();
        }
        self.diagnostics.edit(start, end, inserted);
    }
}

impl Document {
    /// 此文档是否可以交给本机语言服务器。
    pub fn supports_lsp(&self) -> bool {
        self.path
            .as_deref()
            .is_some_and(|path| path.is_absolute() && !winc_backend::is_remote(path))
            && !self.readonly
            && !self.is_pending()
            && self.shows_text()
            && self.text.rope().is_some()
    }

    /// 返回从版本 `revision` 至今的每一次字节改动，从早到晚排列，不合并。
    ///
    /// 服务器的应答晚于后续编辑到达时，据此逐次换算位置：合并成一处会覆盖两次改动之间未变的
    /// 文本。版本未变时返回空表；无法判断时（规则同 [`Document::byte_edit_since`]）返回 `None`。
    pub fn byte_edits_since(&self, revision: u64) -> Option<Vec<ByteEdit>> {
        self.edits.bytes_each_since(revision, self.revision)
    }

    /// 开始跟踪编辑，并返回打开通知所需的文本快照。不支持语言服务器时返回空值。
    ///
    /// 已有的跟踪状态由新的连接替换。初始快照对应当前编辑器版本。
    pub fn attach_lsp(&mut self, encoding: PositionEncoding, sync: SyncKind) -> Option<Rope> {
        if !self.supports_lsp() {
            return None;
        }
        self.lsp = Some(Box::new(Attached {
            encoding,
            sync,
            pending: Vec::new(),
            full: false,
            diagnostics: Diagnostics::default(),
            problems: OnceCell::new(),
        }));
        self.text.rope().cloned()
    }

    /// 停止跟踪，清除待发送的修改与当前诊断。
    pub fn detach_lsp(&mut self) {
        self.lsp = None;
    }

    /// 是否已开始跟踪此文档的编辑。
    pub fn lsp_attached(&self) -> bool {
        self.lsp.is_some()
    }

    /// 取走截至当前版本的改动。需要发送全文时返回当前文本的快照。
    pub fn drain_lsp_changes(&mut self) -> Option<DocumentChanges> {
        let lsp = self.lsp.as_mut()?;
        if std::mem::take(&mut lsp.full) {
            self.text.rope().cloned().map(DocumentChanges::Full)
        } else if lsp.pending.is_empty() {
            None
        } else {
            Some(DocumentChanges::Incremental(std::mem::take(
                &mut lsp.pending,
            )))
        }
    }

    /// 文本从磁盘重读或追加后，清除旧诊断和增量改动，按同步方式安排全文。
    ///
    /// 换入的内容不再符合接入条件时解除跟踪。
    pub(super) fn reset_lsp_text(&mut self) {
        if self.lsp.is_none() {
            return;
        }
        if !self.supports_lsp() {
            self.detach_lsp();
        } else if let Some(lsp) = &mut self.lsp {
            lsp.pending.clear();
            lsp.full = lsp.sync != SyncKind::None;
            lsp.diagnostics = Diagnostics::default();
            lsp.problems.take();
        }
    }

    /// 安装与指定编辑器版本对应的诊断。版本落后或未跟踪此文档时返回 `false`。
    ///
    /// 调用方根据服务器的文档版本确定编辑器版本。未带版本的诊断以最近发送的文本版本为准。
    pub fn set_lsp_diagnostics(&mut self, revision: u64, items: Vec<Diagnostic>) -> bool {
        if revision != self.revision {
            return false;
        }
        let (Some(lsp), Some(text)) = (&mut self.lsp, self.text.rope()) else {
            return false;
        };
        lsp.diagnostics = Diagnostics::new(items.into_iter().filter_map(|item| {
            let range = lsp.encoding.char_range(text, item.range)?;
            Some((range, item))
        }));
        lsp.problems.take();
        true
    }

    /// 返回错误和警告起点所在的行，供概览标尺绘制。未跟踪此文档时返回 `None`。
    ///
    /// 结果在诊断更新或编辑改变行的划分后的首次调用时重新统计，耗时与诊断数成正比；
    /// 其余调用直接返回缓存。
    pub fn lsp_problem_lines(&self) -> Option<&ProblemLines> {
        let lsp = self.lsp.as_ref()?;
        let text = self.text.rope()?;
        Some(lsp.problems.get_or_init(|| {
            ProblemLines::collect(text, lsp.diagnostics.intersect(0, text.len_chars(), true))
        }))
    }

    /// 返回与可见行范围相交的诊断，按字符起点排序。行范围从 0 起，末端不含。
    pub fn lsp_diagnostics(
        &self,
        lines: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, &Diagnostic)> {
        let visible = self.lsp.as_ref().and(self.text.rope()).and_then(|text| {
            if lines.start >= text.len_lines() {
                return None;
            }
            let start = text.line_to_char(lines.start);
            let end = text.line_to_char(lines.end.min(text.len_lines()));
            (lines.start < lines.end).then_some((start, end, lines.end >= text.len_lines()))
        });
        self.lsp.iter().flat_map(move |lsp| {
            visible
                .into_iter()
                .flat_map(move |(start, end, eof)| lsp.diagnostics.intersect(start, end, eof))
        })
    }
}

#[cfg(test)]
mod tests;
