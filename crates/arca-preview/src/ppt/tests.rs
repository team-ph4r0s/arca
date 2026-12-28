use super::draw::render_ppt_slide;
use super::records::{
    ESC_CHILD_ANCHOR, ESC_CLIENT_ANCHOR, ESC_CLIENT_TEXTBOX, ESC_DG_CONTAINER, ESC_OPT, ESC_SP,
    ESC_SP_CONTAINER, ESC_SPGR, ESC_SPGR_CONTAINER, RT_COLOR_SCHEME_ATOM, RT_DOCUMENT,
    RT_DOCUMENT_ATOM, RT_ENVIRONMENT, RT_EX_EMBED, RT_EX_HYPERLINK, RT_EX_OBJ_LIST,
    RT_LIST_WITH_TEXTS, RT_NOTES, RT_PERSIST_DIRECTORY, RT_PP_DRAWING, RT_SLIDE, RT_SLIDE_ATOM,
    RT_SLIDE_PERSIST, RT_SLIDE_SHOW_INFO, RT_USER_EDIT, Recs, TOKEN_ENCRYPTED, TOKEN_PLAIN,
    record_at,
};
use super::text::{
    RT_DATE_FIELD, RT_FONT_COLLECTION, RT_FONT_ENTITY, RT_INTERACTIVE_INFO,
    RT_INTERACTIVE_INFO_ATOM, RT_OUTLINE_REF, RT_SLIDE_NUMBER_FIELD, RT_STYLE_TEXT, RT_TEXT_BYTES,
    RT_TEXT_CHARS, RT_TEXT_HEADER, RT_TX_INTERACTIVE_INFO, TextItem, TextLink, parse_pf,
    text_blocks,
};
use super::*;
use crate::PreviewPolicy;
use crate::model::{FileFormat, Paragraph, Preview, style};
use crate::page::Prim;
use crate::testkit::{Lcg, fuzz_iterations, ok, paragraphs, run, section_of};
use arca_container::cfb::writer::CfbBuilder;

#[test]
fn many_fields_and_links_over_many_paragraphs_cost_their_sum_not_their_product() {
    let units: Vec<u16> = (0..100_000).flat_map(|_| [u16::from(b'a'), 0x0D]).collect();
    let mut t = TextItem { ty: 1, units, ..TextItem::default() };
    t.fields = (0..65_536usize).map(|i| (i * 3, "‹#›")).collect();
    t.links =
        (0..256usize).map(|i| TextLink { start: i * 700, end: i * 700 + 10, id: 1 }).collect();
    t.fields.reverse();
    t.finish();
    let started = std::time::Instant::now();
    let mut out = Vec::new();
    let hrefs = BTreeMap::from([(1u32, "https://x.example/".to_owned())]);
    text_blocks(&t, 0, false, &hrefs, &mut out);
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(out.len() > 50_000);
    let linked = out
        .iter()
        .filter(|(_, b)| matches!(b, Block::Para(p) if p.runs.iter().any(|r| !r.href.is_empty())))
        .count();
    assert!(linked >= 1);
}

fn rec(ver: u8, inst: u16, typ: u16, data: &[u8]) -> Vec<u8> {
    let mut o = (u16::from(ver) | (inst << 4)).to_le_bytes().to_vec();
    o.extend(typ.to_le_bytes());
    o.extend(u32::try_from(data.len()).expect("len").to_le_bytes());
    o.extend(data);
    o
}

fn container(inst: u16, typ: u16, children: &[Vec<u8>]) -> Vec<u8> {
    rec(0xF, inst, typ, &children.concat())
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn header(ty: u32) -> Vec<u8> {
    rec(0, 0, RT_TEXT_HEADER, &ty.to_le_bytes())
}

fn chars(s: &str) -> Vec<u8> {
    rec(0, 0, RT_TEXT_CHARS, &utf16(s))
}

fn bytes(b: &[u8]) -> Vec<u8> {
    rec(0, 0, RT_TEXT_BYTES, b)
}

fn outline_ref(i: u32) -> Vec<u8> {
    rec(0, 0, RT_OUTLINE_REF, &i.to_le_bytes())
}

fn text(ty: u32, s: &str) -> Vec<Vec<u8>> {
    vec![header(ty), chars(s)]
}

fn textbox(items: Vec<Vec<u8>>) -> Vec<u8> {
    container(0, ESC_CLIENT_TEXTBOX, &items)
}

fn shape_with_kind(kind: u16, props: &[(u16, u32)], flags: u32, children: Vec<Vec<u8>>) -> Vec<u8> {
    let mut sp = 1u32.to_le_bytes().to_vec();
    sp.extend(flags.to_le_bytes());
    let mut opt = Vec::new();
    for (id, v) in props {
        opt.extend(id.to_le_bytes());
        opt.extend(v.to_le_bytes());
    }
    let mut kids = vec![
        rec(2, kind, ESC_SP, &sp),
        rec(3, u16::try_from(props.len()).expect("n"), ESC_OPT, &opt),
    ];
    kids.extend(children);
    container(0, ESC_SP_CONTAINER, &kids)
}

fn shape_with(props: &[(u16, u32)], flags: u32, children: Vec<Vec<u8>>) -> Vec<u8> {
    shape_with_kind(0, props, flags, children)
}

fn shape(items: Vec<Vec<u8>>) -> Vec<u8> {
    shape_with(&[], 0, vec![textbox(items)])
}

fn client_anchor_16(top: i16, left: i16, right: i16, bottom: i16) -> Vec<u8> {
    let mut d = Vec::with_capacity(8);
    for v in [top, left, right, bottom] {
        d.extend(v.to_le_bytes());
    }
    rec(0, 0, ESC_CLIENT_ANCHOR, &d)
}

fn spgr_bounds(left: i32, top: i32, right: i32, bottom: i32) -> Vec<u8> {
    let mut d = Vec::with_capacity(16);
    for v in [left, top, right, bottom] {
        d.extend(v.to_le_bytes());
    }
    rec(1, 0, ESC_SPGR, &d)
}

fn drawing(shapes: Vec<Vec<u8>>) -> Vec<u8> {
    container(
        0,
        RT_PP_DRAWING,
        &[container(0, ESC_DG_CONTAINER, &[container(0, ESC_SPGR_CONTAINER, &shapes)])],
    )
}

fn slide(notes_id: u32, hidden: bool, shapes: Vec<Vec<u8>>) -> Vec<u8> {
    let mut atom = vec![0u8; 24];
    atom[16..20].copy_from_slice(&notes_id.to_le_bytes());
    let mut info = vec![0u8; 16];
    if hidden {
        info[10] = 4;
    }
    container(
        0,
        RT_SLIDE,
        &[rec(2, 0, RT_SLIDE_ATOM, &atom), rec(0, 0, RT_SLIDE_SHOW_INFO, &info), drawing(shapes)],
    )
}

fn notes_page(shapes: Vec<Vec<u8>>) -> Vec<u8> {
    container(0, RT_NOTES, &[drawing(shapes)])
}

fn persist_atom(persist: u32, slide_id: u32) -> Vec<u8> {
    let mut d = persist.to_le_bytes().to_vec();
    d.extend([0u8; 8]);
    d.extend(slide_id.to_le_bytes());
    d.extend([0u8; 4]);
    rec(0, 0, RT_SLIDE_PERSIST, &d)
}

type Group = (u32, u32, Vec<Vec<u8>>);

fn text_list(inst: u16, groups: Vec<Group>) -> Vec<u8> {
    let mut kids = Vec::new();
    for (persist, slide_id, items) in groups {
        kids.push(persist_atom(persist, slide_id));
        kids.extend(items);
    }
    container(inst, RT_LIST_WITH_TEXTS, &kids)
}

fn cstring(inst: u16, s: &str) -> Vec<u8> {
    rec(0, inst, records::RT_CSTRING, &utf16(s))
}

fn hyperlink(id: u32, name: &str, target: &str) -> Vec<u8> {
    container(
        0,
        RT_EX_HYPERLINK,
        &[rec(0, 0, 0x0FD3, &id.to_le_bytes()), cstring(0, name), cstring(1, target)],
    )
}

struct Deck {
    out: Vec<u8>,
    last_edit: u32,
}

impl Deck {
    fn new() -> Self {
        Self { out: Vec::new(), last_edit: 0 }
    }

    fn put(&mut self, record: &[u8]) -> usize {
        let at = self.out.len();
        self.out.extend(record);
        at
    }

    fn commit(&mut self, doc_ref: u32, entries: &[(u32, usize)], encrypt_ref: Option<u32>) {
        let mut dir = Vec::new();
        for (id, off) in entries {
            dir.extend((id | (1 << 20)).to_le_bytes());
            dir.extend(u32::try_from(*off).expect("off").to_le_bytes());
        }
        let dir_at = self.put(&rec(0, 0, RT_PERSIST_DIRECTORY, &dir));
        let mut ue = vec![0u8; 8];
        ue.extend(self.last_edit.to_le_bytes());
        ue.extend(u32::try_from(dir_at).expect("dir").to_le_bytes());
        ue.extend(doc_ref.to_le_bytes());
        ue.extend([0u8; 8]);
        if let Some(e) = encrypt_ref {
            ue.extend(e.to_le_bytes());
        }
        let at = self.put(&rec(0, 0, RT_USER_EDIT, &ue));
        self.last_edit = u32::try_from(at).expect("edit");
    }
}

fn current_user(token: u32, edit: u32) -> Vec<u8> {
    let mut d = 0x14u32.to_le_bytes().to_vec();
    d.extend(token.to_le_bytes());
    d.extend(edit.to_le_bytes());
    d.extend([0u8; 8]);
    rec(0, 0, 0x0FF6, &d)
}

fn file_with_pictures(stream: Vec<u8>, user: Option<Vec<u8>>, pics: Option<Vec<u8>>) -> Vec<u8> {
    let mut b = CfbBuilder::new();
    assert!(b.add_stream("PowerPoint Document", stream).is_ok());
    if let Some(u) = user {
        assert!(b.add_stream("Current User", u).is_ok());
    }
    if let Some(p) = pics {
        assert!(b.add_stream("Pictures", p).is_ok());
    }
    b.finish().unwrap_or_default()
}

fn file(stream: Vec<u8>, user: Option<Vec<u8>>) -> Vec<u8> {
    file_with_pictures(stream, user, None)
}

type SlideSpec = (bool, Vec<Vec<u8>>, Option<Vec<Vec<u8>>>);

fn deck(slides: Vec<SlideSpec>, doc_extra: Vec<Vec<u8>>) -> Vec<u8> {
    let mut d = Deck::new();
    let mut entries = Vec::new();
    let mut slide_groups: Vec<Group> = Vec::new();
    let mut notes_groups: Vec<Group> = Vec::new();
    let mut next = 2u32;
    for (i, (hidden, shapes, notes)) in slides.into_iter().enumerate() {
        let notes_slide_id = notes.as_ref().map_or(0, |_| 100 + u32::try_from(i).expect("i"));
        let sid = next;
        next += 1;
        let at = d.put(&slide(notes_slide_id, hidden, shapes));
        entries.push((sid, at));
        slide_groups.push((sid, 10 + u32::try_from(i).expect("i"), Vec::new()));
        if let Some(n) = notes {
            let nid = next;
            next += 1;
            let at = d.put(&notes_page(n));
            entries.push((nid, at));
            notes_groups.push((nid, notes_slide_id, Vec::new()));
        }
    }
    let mut kids = vec![text_list(0, slide_groups), text_list(2, notes_groups)];
    kids.extend(doc_extra);
    let at = d.put(&container(0, RT_DOCUMENT, &kids));
    entries.push((1, at));
    d.commit(1, &entries, None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    file(d.out, Some(cu))
}

type ListedSlide = (bool, Vec<Vec<u8>>, Vec<Vec<u8>>);

fn doc_with_lists(slides: Vec<ListedSlide>, notes_lists: Vec<Vec<Vec<u8>>>) -> Vec<u8> {
    let mut d = Deck::new();
    let mut entries = Vec::new();
    let mut slide_groups: Vec<Group> = Vec::new();
    let mut notes_groups: Vec<Group> = Vec::new();
    let mut next = 2u32;
    for (i, (hidden, shapes, list)) in slides.into_iter().enumerate() {
        let sid = next;
        next += 1;
        let has_notes = notes_lists.get(i).is_some_and(|n| !n.is_empty());
        let nsid = if has_notes { 100 + u32::try_from(i).expect("i") } else { 0 };
        let at = d.put(&slide(nsid, hidden, shapes));
        entries.push((sid, at));
        slide_groups.push((sid, 10 + u32::try_from(i).expect("i"), list));
        if has_notes {
            let nid = next;
            next += 1;
            let at = d.put(&notes_page(vec![shape(vec![outline_ref(0)])]));
            entries.push((nid, at));
            notes_groups.push((nid, nsid, notes_lists.get(i).cloned().unwrap_or_default()));
        }
    }
    let at = d.put(&container(
        0,
        RT_DOCUMENT,
        &[text_list(0, slide_groups), text_list(2, notes_groups)],
    ));
    entries.push((1, at));
    d.commit(1, &entries, None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    file(d.out, Some(cu))
}

fn slides_of(p: &Preview) -> Vec<&crate::model::Section> {
    p.sections.iter().filter(|s| s.kind == SectionKind::Slide).collect()
}

fn lines(s: &crate::model::Section) -> Vec<(ParaStyle, String)> {
    paragraphs(s).into_iter().map(|p| (p.style, p.text())).collect()
}

#[test]
fn titles_bullets_notes_and_hidden_slides() {
    let mut title = text(0, "Quarterly review");
    title.extend(text(5, "by the team"));
    let mut body = text(1, "First\rNested\rSecond");
    let mut pf = Vec::new();
    for (count, indent) in [(6u32, 0u16), (7, 1), (7, 0)] {
        pf.extend(count.to_le_bytes());
        pf.extend(indent.to_le_bytes());
        pf.extend(0u32.to_le_bytes());
    }
    pf.extend(0u32.to_le_bytes());
    body.push(rec(0, 0, RT_STYLE_TEXT, &pf));
    let p = ok(&deck(
        vec![
            (false, vec![shape(title), shape(body)], Some(vec![shape(text(2, "say this aloud"))])),
            (true, vec![shape(text(0, "Secret")), shape(text(4, "hidden slide text"))], None),
        ],
        vec![],
    ));
    assert_eq!(p.format, FileFormat::Ppt);
    let s = slides_of(&p);
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].name, "Quarterly review");
    assert!(!s[0].hidden && s[1].hidden);
    let l = lines(s[0]);
    assert_eq!(l[0], (ParaStyle::Title, "Quarterly review".into()));
    assert!(l.contains(&(ParaStyle::Subtitle, "by the team".into())));
    assert!(l.contains(&(ParaStyle::Note, "say this aloud".into())));
    let body: Vec<_> =
        paragraphs(s[0]).into_iter().filter(|p| p.style == ParaStyle::Body).collect();
    assert_eq!(
        body.iter().map(|p| (p.marker.as_str(), p.level, p.text())).collect::<Vec<_>>(),
        vec![
            ("•", 1, "First".to_owned()),
            ("•", 2, "Nested".to_owned()),
            ("•", 1, "Second".to_owned())
        ]
    );
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::HiddenShown && n.detail == "slides"));
    assert_eq!(l.last().map(|x| x.0), Some(ParaStyle::Note));
}

#[test]
fn hidden_slides_are_omitted_when_the_policy_says_so() {
    let data = deck(
        vec![
            (false, vec![shape(text(0, "Shown"))], None),
            (true, vec![shape(text(0, "Secret"))], None),
        ],
        vec![],
    );
    let policy = PreviewPolicy { reveal_hidden: false, ..PreviewPolicy::default() };
    let p = crate::preview(&data, &policy).expect("preview");
    assert_eq!(slides_of(&p).len(), 1);
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::HiddenOmitted));
}

#[test]
fn text_in_the_document_list_and_unreferenced_text() {
    let list: Vec<Vec<u8>> =
        [text(4, "orphan text"), text(0, "From the list"), text(1, "also orphan")].concat();
    let p =
        ok(&doc_with_lists(vec![(false, vec![shape(vec![outline_ref(1)])], list)], vec![vec![]]));
    let s = slides_of(&p);
    assert_eq!(s.len(), 1);
    let l = lines(s[0]);
    assert_eq!(l[0], (ParaStyle::Title, "From the list".into()));
    let texts: Vec<_> = l.iter().map(|x| x.1.as_str()).collect();
    assert!(texts.contains(&"orphan text") && texts.contains(&"also orphan"), "{texts:?}");
    assert_eq!(s[0].name, "From the list");
}

#[test]
fn notes_are_found_through_the_slide_id() {
    let slide_list = text(0, "Title");
    let notes_list = text(2, "Remember to breathe");
    let p = ok(&doc_with_lists(
        vec![(false, vec![shape(vec![outline_ref(0)])], slide_list)],
        vec![notes_list],
    ));
    let l = lines(slides_of(&p)[0]);
    assert!(l.contains(&(ParaStyle::Note, "Remember to breathe".into())), "{l:?}");
}

#[test]
fn single_byte_text_and_line_breaks() {
    let items = vec![header(4), bytes(b"caf\xE9 \xFC\x0Bline two\rsecond paragraph\r\r")];
    let p = ok(&deck(vec![(false, vec![shape(items)], None)], vec![]));
    let l = lines(slides_of(&p)[0]);
    assert_eq!(l[0].1, "café ü\nline two");
    assert_eq!(l[1].1, "second paragraph");
    assert_eq!(l.len(), 2);
}

#[test]
fn field_characters_get_labels_and_page_numbers_are_dropped() {
    let page =
        shape(vec![header(4), chars("Page *"), rec(0, 0, RT_SLIDE_NUMBER_FIELD, &[5, 0, 0, 0])]);
    let only_number =
        shape(vec![header(4), chars("*"), rec(0, 0, RT_SLIDE_NUMBER_FIELD, &[0, 0, 0, 0])]);
    let date = shape(vec![
        header(4),
        chars("Updated *"),
        rec(0, 0, RT_DATE_FIELD, &[8, 0, 0, 0, 0, 0, 0, 0]),
    ]);
    let p = ok(&deck(vec![(false, vec![page, only_number, date], None)], vec![]));
    let l = lines(slides_of(&p)[0]);
    assert_eq!(
        l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
        vec!["Page ‹#›", "Updated ‹date›"]
    );
}

#[test]
fn hidden_and_deleted_shapes_are_labelled() {
    let hidden = shape_with(&[(0x03BF, 0x0002_0002)], 0, vec![textbox(text(4, "invisible text"))]);
    let not_hidden =
        shape_with(&[(0x03BF, 0x0000_0002)], 0, vec![textbox(text(4, "visible text"))]);
    let deleted = shape_with(&[], 0x08, vec![textbox(text(4, "removed text"))]);
    let p = ok(&deck(vec![(false, vec![hidden, not_hidden, deleted], None)], vec![]));
    let ps = paragraphs(slides_of(&p)[0]);
    let bits = |t: &str| ps.iter().find(|x| x.text() == t).map(|x| x.runs[0].style);
    assert_eq!(bits("invisible text").map(|b| b & style::HIDDEN), Some(style::HIDDEN));
    assert_eq!(bits("visible text").map(|b| b & (style::HIDDEN | style::DELETED)), Some(0));
    assert_eq!(bits("removed text").map(|b| b & style::DELETED), Some(style::DELETED));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::HiddenShown));
    let policy = PreviewPolicy { reveal_hidden: false, ..PreviewPolicy::default() };
    let hidden = shape_with(&[(0x03BF, 0x0002_0002)], 0, vec![textbox(text(4, "invisible text"))]);
    let p = crate::preview(
        &deck(vec![(false, vec![hidden, shape(text(4, "shown"))], None)], vec![]),
        &policy,
    )
    .expect("preview");
    let all: String = slides_of(&p).iter().flat_map(|s| paragraphs(s)).map(|x| x.text()).collect();
    assert_eq!(all, "shown");
}

#[test]
fn pictures_are_counted() {
    let pic = shape_with(&[(0x4104, 3)], 0, vec![]);
    let p = ok(&deck(vec![(false, vec![pic, shape(text(0, "T"))], None)], vec![]));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::ImagesNotShown && n.count == 1));
}

fn style_atom(units: u32, cfs: &[(u32, u32, u16)]) -> Vec<u8> {
    let mut d = (units + 1).to_le_bytes().to_vec();
    d.extend(0u16.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    for &(count, mask, bits) in cfs {
        d.extend(count.to_le_bytes());
        d.extend(mask.to_le_bytes());
        if mask & 0x3EB7 != 0 {
            d.extend(bits.to_le_bytes());
        }
        if mask & 0x2_0000 != 0 {
            d.extend(24u16.to_le_bytes());
        }
        if mask & 0x4_0000 != 0 {
            d.extend([1, 2, 3, 4]);
        }
    }
    rec(0, 0, RT_STYLE_TEXT, &d)
}

#[test]
fn character_runs_give_bold_italic_and_underline() {
    let text = "ab\rcdef g";
    let cfs = [
        (2, 0x1, 0x1),
        (1, 0x0, 0),
        (2, 0x3 | 0x2_0000 | 0x4_0000, 0x3),
        (2, 0x0, 0),
        (1, 0x0, 0),
        (2, 0x4, 0x4),
    ];
    let t = vec![header(1), chars(text), style_atom(9, &cfs)];
    let p = ok(&deck(vec![(false, vec![shape(t)], None)], vec![]));
    let ps = paragraphs(section_of(&p, SectionKind::Slide).expect("a slide"));
    assert_eq!(ps.len(), 2);
    assert_eq!((ps[0].runs[0].text.as_str(), ps[0].runs[0].style), ("ab", style::BOLD));
    let second: Vec<(&str, u16)> = ps[1].runs.iter().map(|r| (r.text.as_str(), r.style)).collect();
    assert_eq!(
        second,
        vec![("cd", style::BOLD | style::ITALIC), ("ef ", 0), ("g", style::UNDERLINE)]
    );
}

#[test]
fn the_rich_deck_made_by_libreoffice_has_its_table_styles_and_link() {
    let data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/deck-rich.ppt"))
            .expect("the fixture");
    let p = ok(&data);
    let table = p
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .expect("the table slide");
    let cells: Vec<Vec<String>> = table
        .rows
        .iter()
        .map(|r| r.cells.iter().map(|c| c.paras.iter().map(Paragraph::text).collect()).collect())
        .collect();
    assert_eq!(
        cells,
        vec![
            vec!["R1C1", "R1C2", "R1C3"],
            vec!["R2C1", "R2C2", "R2C3"],
            vec!["R3C1", "R3C2", "R3C3"]
        ]
    );
    let runs: Vec<&crate::model::Run> = p
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .filter_map(|b| match b {
            Block::Para(p) => Some(p),
            _ => None,
        })
        .flat_map(|p| &p.runs)
        .collect();
    assert!(
        runs.iter().any(|r| r.text == "Жирный курсив" && r.style == style::BOLD | style::ITALIC),
        "{runs:?}"
    );
    assert!(
        runs.iter().any(|r| r.text.contains("Перейти") && r.href == "https://example.org/path?q=1"),
        "{runs:?}"
    );
}

#[test]
fn a_link_inside_the_text_carries_its_target() {
    let links = container(
        0,
        RT_EX_OBJ_LIST,
        &[hyperlink(7, "x", "https://example.org/a"), hyperlink(8, "y", "https://example.org/b")],
    );
    let info = |id: u32| {
        let mut atom = vec![0u8; 16];
        atom[4..8].copy_from_slice(&id.to_le_bytes());
        container(0, RT_INTERACTIVE_INFO, &[rec(0, 0, RT_INTERACTIVE_INFO_ATOM, &atom)])
    };
    let range = |a: u32, b: u32| {
        let mut d = a.to_le_bytes().to_vec();
        d.extend(b.to_le_bytes());
        rec(0, 0, RT_TX_INTERACTIVE_INFO, &d)
    };
    let t = vec![
        header(1),
        chars("see here and there"),
        info(7),
        range(4, 8),
        info(8),
        range(13, 18),
        info(99),
        range(0, 3),
        info(8),
        range(u32::MAX, 3),
    ];
    let p = ok(&deck(vec![(false, vec![shape(t)], None)], vec![links]));
    let para = &paragraphs(section_of(&p, SectionKind::Slide).expect("a slide"))[0];
    let runs: Vec<(&str, &str)> =
        para.runs.iter().map(|r| (r.text.as_str(), r.href.as_str())).collect();
    assert_eq!(
        runs,
        vec![
            ("see ", ""),
            ("here", "https://example.org/a"),
            (" and ", ""),
            ("there", "https://example.org/b")
        ]
    );
}

fn cell_shape(anchor: [i32; 4], s: &str) -> Vec<u8> {
    let mut a = Vec::new();
    for v in anchor {
        a.extend(v.to_le_bytes());
    }
    shape_with(&[], 0, vec![rec(0, 0, ESC_CHILD_ANCHOR, &a), textbox(text(4, s))])
}

fn group_of(cells: Vec<Vec<u8>>) -> Vec<u8> {
    let mut kids = vec![shape_with(&[], 1, vec![])];
    kids.extend(cells);
    container(0, ESC_SPGR_CONTAINER, &kids)
}

#[test]
fn a_group_of_aligned_cells_is_a_table() {
    let x = [0, 1000, 2000, 3000];
    let y = [0, 400, 800];
    let mut cells = Vec::new();
    for (r, top) in y.iter().enumerate() {
        for (c, left) in x.iter().take(3).enumerate() {
            if r == 1 && c == 1 {
                cells.push(cell_shape([*left, *top, 3000, top + 400], "wide"));
                continue;
            }
            if r == 1 && c == 2 {
                continue;
            }
            cells.push(cell_shape([*left, *top, left + 1000, top + 400], &format!("r{r}c{c}")));
        }
    }
    let table = group_of(cells);
    let p = ok(&deck(
        vec![(false, vec![shape(text(0, "Title")), table, shape(text(1, "after"))], None)],
        vec![],
    ));
    let s = section_of(&p, SectionKind::Slide).expect("a slide");
    let t = s
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .expect("a table");
    let rows: Vec<Vec<(String, u16)>> = t
        .rows
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| (c.paras.iter().map(Paragraph::text).collect::<String>(), c.span))
                .collect()
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            vec![("r0c0".to_owned(), 1), ("r0c1".to_owned(), 1), ("r0c2".to_owned(), 1)],
            vec![("r1c0".to_owned(), 1), ("wide".to_owned(), 2)],
            vec![("r2c0".to_owned(), 1), ("r2c1".to_owned(), 1), ("r2c2".to_owned(), 1)],
        ]
    );
    let text: String = paragraphs(s).iter().map(|p| p.text()).collect::<Vec<_>>().join("|");
    assert!(text.contains("Title") && text.contains("after"), "{text}");
}

#[test]
fn groups_that_are_not_tables_stay_as_text() {
    let side = group_of(vec![
        cell_shape([0, 0, 1000, 400], "left"),
        cell_shape([1000, 0, 2000, 400], "right"),
    ]);
    let diagonal = group_of(vec![
        cell_shape([0, 0, 500, 200], "d1"),
        cell_shape([600, 300, 1100, 500], "d2"),
        cell_shape([1200, 600, 1700, 800], "d3"),
        cell_shape([1800, 900, 2300, 1100], "d4"),
    ]);
    let p = ok(&deck(vec![(false, vec![side, diagonal], None)], vec![]));
    let s = section_of(&p, SectionKind::Slide).expect("a slide");
    assert!(!s.blocks.iter().any(|b| matches!(b, Block::Table(_))));
    let text: String = paragraphs(s).iter().map(|p| p.text()).collect::<Vec<_>>().join("|");
    assert_eq!(text, "left|right|d1|d2|d3|d4");
}

#[test]
fn hyperlinks_are_listed_with_their_targets() {
    let links = container(
        0,
        RT_EX_OBJ_LIST,
        &[
            hyperlink(1, "Click me", "https://evil.example/x"),
            hyperlink(2, "", "https://plain.example"),
            rec(0, 0, 0x0FD3, &[0; 4]),
        ],
    );
    let p = ok(&deck(vec![(false, vec![shape(text(0, "Title"))], None)], vec![links]));
    let s = p.sections.iter().find(|s| s.name == "Hyperlinks").expect("links");
    let ps = paragraphs(s);
    assert_eq!(ps[0].runs[0].href, "https://evil.example/x");
    assert!(ps[0].text().contains("Click me") && ps[0].text().contains("https://evil.example/x"));
    assert_eq!(ps[1].text(), "https://plain.example");
}

#[test]
fn embedded_objects_are_flagged() {
    let extra = container(0, RT_EX_OBJ_LIST, &[container(0, RT_EX_EMBED, &[])]);
    let p = ok(&deck(vec![(false, vec![shape(text(0, "T"))], None)], vec![extra]));
    assert!(
        p.notices
            .iter()
            .any(|n| n.kind == NoticeKind::Unsupported && n.detail.contains("embedded"))
    );
}

#[test]
fn the_newest_revision_wins_and_old_slides_are_counted() {
    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(text(0, "Original"))]));
    let s2 = d.put(&slide(0, false, vec![shape(text(0, "Second"))]));
    let doc1 =
        d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![]), (3, 11, vec![])])]));
    d.commit(1, &[(1, doc1), (2, s1), (3, s2)], None);
    let s2b = d.put(&slide(0, false, vec![shape(text(0, "Second, edited"))]));
    let doc2 =
        d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![]), (3, 11, vec![])])]));
    d.commit(1, &[(1, doc2), (3, s2b)], None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    let p = ok(&file(d.out, Some(cu)));
    let names: Vec<_> = slides_of(&p).iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Original", "Second, edited"]);
    assert!(
        p.notices.iter().any(|n| n.kind == NoticeKind::Skipped
            && n.detail.contains("older revisions")
            && n.detail.ends_with('1')),
        "{:?}",
        p.notices
    );
}

fn fonts_of(charset: u8) -> Vec<u8> {
    let mut face = vec![0u8; 68];
    if let Some(b) = face.get_mut(64) {
        *b = charset;
    }
    container(
        0,
        RT_ENVIRONMENT,
        &[container(0, RT_FONT_COLLECTION, &[rec(0, 0, RT_FONT_ENTITY, &face)])],
    )
}

fn deck_with_one_byte_text(fonts: Option<Vec<u8>>, text_bytes: &[u8]) -> Preview {
    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(vec![header(0), bytes(text_bytes)])]));
    let mut kids = Vec::new();
    kids.extend(fonts);
    kids.push(text_list(0, vec![(2, 10, vec![])]));
    let doc = d.put(&container(0, RT_DOCUMENT, &kids));
    d.commit(1, &[(1, doc), (2, s1)], None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    ok(&file(d.out, Some(cu)))
}

#[test]
fn one_byte_text_follows_the_character_set_of_the_fonts() {
    let cyrillic = [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2];
    let p = deck_with_one_byte_text(Some(fonts_of(204)), &cyrillic);
    assert_eq!(slides_of(&p)[0].name, "Привет");
    let p = deck_with_one_byte_text(Some(fonts_of(238)), &[0xA3, 0xF3, 0x64, 0x9F]);
    assert_eq!(slides_of(&p)[0].name, "Łódź");
    let p = deck_with_one_byte_text(None, &[0x93, b'a', 0x94, 0xE9]);
    assert_eq!(slides_of(&p)[0].name, "“a”é");
}

#[test]
fn deleted_slides_are_not_shown_but_counted() {
    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(text(0, "Kept"))]));
    let _gone = d.put(&slide(0, false, vec![shape(text(0, "Deleted earlier"))]));
    let doc = d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![])])]));
    d.commit(1, &[(1, doc), (2, s1)], None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    let p = ok(&file(d.out, Some(cu)));
    assert_eq!(slides_of(&p).len(), 1);
    assert_eq!(slides_of(&p)[0].name, "Kept");
    assert!(
        p.notices
            .iter()
            .any(|n| n.kind == NoticeKind::Skipped && n.detail.contains("older revisions"))
    );
}

#[test]
fn encrypted_presentations_are_reported() {
    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(text(0, "Hi"))]));
    let doc = d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![])])]));
    d.commit(1, &[(1, doc), (2, s1)], None);
    let encrypted_token = file(d.out.clone(), Some(current_user(TOKEN_ENCRYPTED, d.last_edit)));
    assert_eq!(run(&encrypted_token), Err(PreviewError::Encrypted));

    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(text(0, "Hi"))]));
    let doc = d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![])])]));
    d.commit(1, &[(1, doc), (2, s1)], Some(7));
    let session = file(d.out.clone(), Some(current_user(TOKEN_PLAIN, d.last_edit)));
    assert_eq!(run(&session), Err(PreviewError::Encrypted));
}

#[test]
fn a_damaged_edit_chain_falls_back_to_a_scan() {
    let mut d = Deck::new();
    d.put(&slide(0, false, vec![shape(text(0, "Found by scanning"))]));
    d.put(&container(0, RT_DOCUMENT, &[text_list(0, vec![(2, 10, vec![])])]));
    let p = ok(&file(d.out, None));
    assert_eq!(slides_of(&p).len(), 1);
    assert_eq!(slides_of(&p)[0].name, "Found by scanning");
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::BestEffort));
    let mut d = Deck::new();
    d.put(&slide(0, false, vec![shape(text(0, "Still found"))]));
    let p = ok(&file(d.out, Some(current_user(TOKEN_PLAIN, 0xFFFF_FF00))));
    assert_eq!(slides_of(&p).len(), 1);
}

#[test]
fn broken_files_fail_cleanly() {
    assert!(matches!(run(&file(Vec::new(), None)), Err(PreviewError::Malformed(_)) | Ok(_)));
    let mut b = CfbBuilder::new();
    assert!(b.add_stream("Current User", vec![0; 30]).is_ok());
    assert!(b.add_stream("PowerPoint Document", vec![0xFF; 100]).is_ok());
    let _ = run(&b.finish().unwrap_or_default());
    let mut d = Deck::new();
    let _doc = d.put(&container(0, RT_DOCUMENT, &[]));
    let mut ue = vec![0u8; 8];
    ue.extend(u32::try_from(d.out.len()).expect("n").to_le_bytes());
    ue.extend(0u32.to_le_bytes());
    ue.extend(1u32.to_le_bytes());
    ue.extend([0u8; 8]);
    let at = d.put(&rec(0, 0, RT_USER_EDIT, &ue));
    let _ = run(&file(d.out, Some(current_user(TOKEN_PLAIN, u32::try_from(at).expect("at")))));
}

#[test]
fn paragraph_formatting_is_read_defensively() {
    let mut d = 5u32.to_le_bytes().to_vec();
    d.extend(2u16.to_le_bytes());
    d.extend((0x0001u32 | 0x0800).to_le_bytes());
    d.extend(0u16.to_le_bytes());
    d.extend(1u16.to_le_bytes());
    d.extend(1u32.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    let runs = parse_pf(&d, 5).0;
    assert_eq!(runs.len(), 2);
    assert_eq!(
        (runs[0].count, runs[0].indent, runs[0].bullet, runs[0].align),
        (5, 2, Some(false), Some(1))
    );
    let mut full = 3u32.to_le_bytes().to_vec();
    full.extend(1u16.to_le_bytes());
    let mask = 0x0F
        | 0x80
        | 0x10
        | 0x40
        | 0x20
        | 0x800
        | 0x1000
        | 0x2000
        | 0x4000
        | 0x100
        | 0x400
        | 0x8000
        | 0x10_0000
        | 0x1_0000
        | 0xE_0000
        | 0x20_0000;
    full.extend(u32::try_from(mask).expect("mask").to_le_bytes());
    full.extend(1u16.to_le_bytes());
    full.extend([0u8; 2 + 2 + 2 + 4]);
    full.extend(2u16.to_le_bytes());
    full.extend([0u8; 2 * 6]);
    full.extend(2u16.to_le_bytes());
    full.extend([0u8; 8]);
    full.extend([0u8; 2 * 3]);
    full.extend(1u32.to_le_bytes());
    full.extend(7u16.to_le_bytes());
    full.extend(0u32.to_le_bytes());
    let (runs, rest) = parse_pf(&full, 3);
    assert_eq!(rest, Some(full.len()));
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!((runs[0].bullet, runs[0].align, runs[1].indent), (Some(true), Some(2), 7));
    assert!(parse_pf(&full[..12], 3).0.len() <= 1);
    assert!(parse_pf(&[], 3).0.is_empty());
    let huge = [0xFF; 64];
    let _ = parse_pf(&huge, 1 << 20);
}

#[test]
fn records_are_walked_safely() {
    let mut data = rec(0, 0, 1, &[1, 2, 3]);
    data.extend([0x00, 0x00, 0x02, 0x00, 0xFF, 0xFF, 0xFF, 0x7F]);
    let all: Vec<_> = (Recs { buf: &data, pos: 0 }).collect();
    assert_eq!(all.len(), 1);
    assert!(record_at(&data, usize::MAX).is_none());
    assert!(record_at(&data, 5).is_none());
}

fn sample() -> (Vec<u8>, Vec<u8>) {
    let mut d = Deck::new();
    let s1 = d.put(&slide(0, false, vec![shape(text(0, "Fuzz title")), shape(text(1, "a\rb\rc"))]));
    let n = d.put(&notes_page(vec![shape(text(2, "note"))]));
    let s2 = d.put(&slide(100, true, vec![shape(vec![outline_ref(0)])]));
    let links = container(0, RT_EX_OBJ_LIST, &[hyperlink(1, "n", "https://x.example")]);
    let doc = d.put(&container(
        0,
        RT_DOCUMENT,
        &[
            text_list(0, vec![(2, 10, vec![]), (4, 11, text(4, "listed"))]),
            text_list(2, vec![(3, 100, vec![])]),
            links,
        ],
    ));
    d.commit(1, &[(1, doc), (2, s1), (3, n), (4, s2)], None);
    let cu = current_user(TOKEN_PLAIN, d.last_edit);
    (d.out, cu)
}

#[test]
fn the_sample_deck_reads_as_expected() {
    let (stream, cu) = sample();
    let p = ok(&file(stream, Some(cu)));
    assert_eq!(slides_of(&p).len(), 2);
    assert!(section_of(&p, SectionKind::Slide).is_some());
    assert!(slides_of(&p)[1].hidden);
}

#[test]
fn a_binary_deck_is_drawn_slide_by_slide() {
    let (stream, cu) = sample();
    let data = file(stream, Some(cu));
    let policy = PreviewPolicy::default();
    let first = crate::render_page(&data, 0, &policy).expect("slide 1");
    assert_eq!((first.width, first.height, first.pages), (720.0, 540.0, 2));
    let text: String = first
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.contains("Fuzz title"), "{text}");
    assert!(crate::render_page(&data, 1, &policy).is_ok());
    assert!(crate::render_page(&data, 2, &policy).is_err());
}

#[test]
fn mutated_decks_never_panic() {
    let (stream, cu) = sample();
    let mut rng = Lcg::new(99);
    for i in 0..fuzz_iterations(800) {
        let mut m = stream.clone();
        let mut u = cu.clone();
        rng.mutate(&mut m, 1 + (i % 6));
        if i % 7 == 0 {
            rng.mutate(&mut u, 1);
        }
        if i % 11 == 0 {
            m.truncate(rng.below(m.len()));
        }
        let _ = run(&file(m, Some(u)));
    }
}

#[test]
fn real_presentations_from_the_corpus() {
    let Ok(dir) = std::env::var("ARCA_CORPUS_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let (Ok(ppt), Ok(pptx)) =
        (std::fs::read(dir.join("slides.ppt")), std::fs::read(dir.join("slides.pptx")))
    else {
        return;
    };
    let (a, b) = (ok(&ppt), ok(&pptx));
    let texts = |p: &Preview| -> Vec<(String, Vec<String>)> {
        slides_of(p)
            .iter()
            .map(|s| (s.name.clone(), paragraphs(s).iter().map(|x| x.text()).collect()))
            .collect()
    };
    assert_eq!(texts(&a), texts(&b));
    let cf = CompoundFile::parse(&ppt, PreviewPolicy::default().cfb).expect("cfb");
    let stream = cf.read_stream(cf.find("PowerPoint Document").expect("stream")).expect("read");
    let cu = cf.read_stream(cf.find("Current User").expect("cu")).expect("read");
    let mut rng = Lcg::new(3);
    for _ in 0..fuzz_iterations(300) {
        let mut m = stream.clone();
        rng.mutate(&mut m, 4);
        let _ = run(&file(m, Some(cu.clone())));
    }
}

// ---------------------------------------------------------------------------------------------
// Escher vector slide renderer tests

fn all_prims_finite(prims: &[Prim]) -> bool {
    prims.iter().all(|p| match p {
        Prim::Path { ops, width, .. } => ops.iter().all(|v| v.is_finite()) && width.is_finite(),
        Prim::PathEx { ops, width, dash, dash_offset, miter_limit, .. } => {
            ops.iter().all(|v| v.is_finite())
                && width.is_finite()
                && dash.iter().all(|v| v.is_finite() && *v > 0.0)
                && dash_offset.is_finite()
                && miter_limit.is_finite()
        }
        Prim::Text { x, y, size, angle, width, .. } => {
            [x, y, size, angle, width].iter().all(|v| v.is_finite())
        }
        Prim::Image { m, .. } => m.iter().all(|v| v.is_finite()),
        Prim::Clip { x, y, w, h } => [x, y, w, h].iter().all(|v| v.is_finite()),
        Prim::ClipPath { ops, .. } => ops.iter().all(|v| v.is_finite()),
        Prim::Save | Prim::Restore => true,
    })
}

#[test]
fn escher_renderer_uses_document_atom_slide_size_and_background() {
    let mut doc_atom = vec![0u8; 40];
    doc_atom[0..4].copy_from_slice(&(7680i32).to_le_bytes()); // 960 pt
    doc_atom[4..8].copy_from_slice(&(4320i32).to_le_bytes()); // 540 pt
    let bg = shape_with_kind(1, &[(0x0181, 0x0000_00FF), (0x01BF, 0x0010_0010)], 0x0400, vec![]);
    let dg = container(0, ESC_DG_CONTAINER, &[bg, container(0, ESC_SPGR_CONTAINER, &[])]);
    let s = container(0, RT_SLIDE, &[container(0, RT_PP_DRAWING, &[dg])]);
    let mut d = Deck::new();
    let s_off = d.put(&s);
    let doc = d.put(&container(
        0,
        RT_DOCUMENT,
        &[rec(1, 0, RT_DOCUMENT_ATOM, &doc_atom), text_list(0, vec![(2, 10, vec![])])],
    ));
    d.commit(1, &[(1, doc), (2, s_off)], None);
    let data = file(d.out, Some(current_user(TOKEN_PLAIN, d.last_edit)));
    let page = render_ppt_slide(&data, 0, &PreviewPolicy::default()).expect("render");
    assert_eq!((page.width, page.height, page.pages), (960.0, 540.0, 1));
    assert!(all_prims_finite(&page.prims));
    assert!(matches!(page.prims.first(), Some(Prim::Path { fill: 0xFFFF_0000, .. })));
}

#[test]
fn escher_renderer_draws_shapes_dashes_rotation_flips_and_group_transforms() {
    let dashed_rect = shape_with_kind(
        1,
        &[
            (0x0181, 0x00FF_0000), // blue fill
            (0x01C0, 0x0000_FF00), // green line
            (0x01CB, 25_400),      // 2 pt
            (0x01CE, 1),           // dashSys
            (0x0004, 0x002D_0000), // 45 deg
        ],
        0x0040, // flipH
        vec![client_anchor_16(80, 160, 960, 480)],
    );
    let ellipse = shape_with_kind(
        3,
        &[(0x0181, 0x0000_8080)],
        0,
        vec![client_anchor_16(100, 1000, 1800, 900)],
    );
    let diamond = shape_with_kind(4, &[], 0, vec![client_anchor_16(1000, 160, 800, 1600)]);
    let tri = shape_with_kind(5, &[], 0x0080, vec![client_anchor_16(1000, 900, 1500, 1600)]);
    let arrow = shape_with_kind(13, &[], 0, vec![client_anchor_16(1000, 1600, 2400, 1500)]);
    let line = shape_with_kind(
        20,
        &[(0x01C0, 0x0000_0000)],
        0,
        vec![client_anchor_16(1800, 160, 2400, 2200)],
    );

    let grp_head = shape_with_kind(
        0,
        &[],
        1,
        vec![spgr_bounds(0, 0, 100, 100), client_anchor_16(2000, 160, 1760, 2800)],
    );
    let mut ca = Vec::new();
    for v in [10i32, 20, 60, 80] {
        ca.extend(v.to_le_bytes());
    }
    let grp_child =
        shape_with_kind(1, &[(0x0181, 0x0000_0088)], 0, vec![rec(0, 0, ESC_CHILD_ANCHOR, &ca)]);
    let grp = container(0, ESC_SPGR_CONTAINER, &[grp_head, grp_child]);

    let data = deck(
        vec![(false, vec![dashed_rect, ellipse, diamond, tri, arrow, line, grp], None)],
        vec![],
    );
    let page = render_ppt_slide(&data, 0, &PreviewPolicy::default()).expect("render");
    assert!(all_prims_finite(&page.prims));
    assert!(page.prims.iter().any(|p| matches!(p, Prim::PathEx { dash, .. } if !dash.is_empty())));
    assert!(page.prims.len() >= 8, "expected background + 7 shapes, got {}", page.prims.len());
}

#[test]
fn escher_renderer_draws_textbox_with_style_runs_and_wrapping() {
    let content = "Hello brave new world";
    let mut st = Vec::new();
    st.extend(u32::try_from(content.len() + 1).expect("n").to_le_bytes());
    st.extend(0u16.to_le_bytes()); // indent
    st.extend(0x0800u32.to_le_bytes()); // align
    st.extend(1u16.to_le_bytes()); // center
    st.extend(u32::try_from(content.len() + 1).expect("n").to_le_bytes());
    st.extend((0x3u32 | 0x2_0000 | 0x4_0000).to_le_bytes()); // bold+italic+size+color
    st.extend(0x3u16.to_le_bytes());
    st.extend(20u16.to_le_bytes()); // 20 pt
    st.extend([0x11, 0x22, 0x33, 0xFE]); // RGB 0x112233
    let tb = shape_with_kind(
        202,
        &[(0x01BF, 0x0010_0000), (0x01FF, 0x0008_0000)],
        0,
        vec![
            client_anchor_16(160, 160, 1200, 1600), // narrow 130 pt box -> wraps!
            textbox(vec![header(4), chars(content), rec(0, 0, RT_STYLE_TEXT, &st)]),
        ],
    );
    let data = deck(vec![(false, vec![tb], None)], vec![]);
    let page = render_ppt_slide(&data, 0, &PreviewPolicy::default()).expect("render");
    assert!(all_prims_finite(&page.prims));
    let texts: Vec<_> = page
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim::Text { text, size, style, color, .. } => {
                Some((text.as_str(), *size, *style, *color))
            }
            _ => None,
        })
        .collect();
    assert!(texts.len() >= 2, "expected wrapped lines, got {texts:?}");
    assert_eq!(texts[0].1, 20.0);
    assert_eq!(texts[0].2, crate::page::style::BOLD | crate::page::style::ITALIC);
    assert_eq!(texts[0].3, 0xFF11_2233);
}

#[test]
fn escher_renderer_emits_image_prims_with_pib_and_missing_fallback() {
    let valid_pic =
        shape_with_kind(75, &[(0x4104, 1)], 0, vec![client_anchor_16(80, 80, 880, 880)]);
    let missing_pic =
        shape_with_kind(75, &[(0x4104, 9)], 0, vec![client_anchor_16(80, 960, 1760, 880)]);
    let pics = rec(0, 0x6E0, 0xF01E, &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut d = Deck::new();
    let s_off = d.put(&slide(0, false, vec![valid_pic, missing_pic]));
    let scheme = rec(0, 0, RT_COLOR_SCHEME_ATOM, &[0u8; 32]);
    let doc = d.put(&container(0, RT_DOCUMENT, &[scheme, text_list(0, vec![(2, 10, vec![])])]));
    d.commit(1, &[(1, doc), (2, s_off)], None);
    let data = file_with_pictures(d.out, Some(current_user(TOKEN_PLAIN, d.last_edit)), Some(pics));
    let page = render_ppt_slide(&data, 0, &PreviewPolicy::default()).expect("render");
    assert!(all_prims_finite(&page.prims));
    let imgs: Vec<_> = page
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim::Image { id, label, .. } => Some((*id, label.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(imgs, vec![(1, "png"), (IMAGE_NONE, "")]);
}

#[test]
fn escher_renderer_handles_hostile_and_out_of_bounds_inputs() {
    let bad_grp = container(
        0,
        ESC_SPGR_CONTAINER,
        &[
            shape_with_kind(
                0,
                &[],
                1,
                vec![spgr_bounds(50, 50, 50, 50), client_anchor_16(0, 0, 100, 100)],
            ),
            shape_with_kind(
                1,
                &[],
                0,
                vec![client_anchor_16(i16::MIN, i16::MIN, i16::MAX, i16::MAX)],
            ),
        ],
    );
    let data = deck(vec![(false, vec![bad_grp], None)], vec![]);
    let page = render_ppt_slide(&data, 0, &PreviewPolicy::default()).expect("render");
    assert!(all_prims_finite(&page.prims));
    assert_eq!(
        render_ppt_slide(&data, 1, &PreviewPolicy::default()),
        Err(PreviewError::Malformed("the document has no such page".into()))
    );
}
