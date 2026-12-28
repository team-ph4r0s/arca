#!/usr/bin/env python3
"""Generate benign, inert QA demo documents for OOO Romashka (2026) and MMS.

Pure Python 3 standard library only (no pip dependencies required).
If Pillow (PIL) is installed, it is used optionally to render a sharper JPEG
graphic before injecting the stdlib-built APP1 Exif segment; otherwise a
pure-stdlib baseline DCT JPEG encoder is used.

All generated files are 100% benign, inert QA fixtures:
- No malware, exploit code, shell commands, or network calls.
- All external URLs use the RFC 2606 reserved `.invalid` domain.
- The `.docm` VBA module is a harmless no-op comment stub.
- The PDF QA markers are harmless inert structural tokens.
"""

from __future__ import annotations

import argparse
import io
import math
import struct
import zipfile
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple
from xml.sax.saxutils import escape as xml_escape

try:
    from PIL import Image, ImageDraw  # type: ignore[import-not-found]

    _HAS_PIL = True
except ImportError:
    _HAS_PIL = False

# Deterministic ZIP timestamp: 2026-12-15 10:00:00
_ZIP_DATE_TIME = (2026, 12, 15, 10, 0, 0)
_DOC_TIMESTAMP = "2026-12-15T10:00:00Z"

# Unified Arca visual palette (hex without '#')
_TEAL = "0B6B63"
_TEAL_DARK = "08504A"
_TEAL_MINT = "4FD1C5"
_TEAL_SOFT = "E6F2F0"
_SLATE = "11181C"
_MUTED = "52606D"
_BG = "F7F8F9"
_WHITE = "FFFFFF"
_BORDER = "D8E0E5"

_COMPANY = "ООО «Ромашка»"
_REPORT_TITLE = "Финансовый отчёт за 2026 год"
_REPORT_SUBTITLE = "Подготовлено: финансовый отдел, декабрь 2026"
_TRACKER_PIXEL_URL = "https://tracker.invalid/pixel.gif"
_TRACKER_PDF_URL = "https://tracker.invalid/report"
_TRACKER_BANNER_URL = "https://tracker.invalid/banner.jpg"

# Reconciled financial dataset (млн руб.)
_QUARTERS = [
    ("Q1 2026", 104.2, 81.5),
    ("Q2 2026", 118.6, 90.8),
    ("Q3 2026", 124.1, 94.2),
    ("Q4 2026", 135.5, 101.1),
]
_EXPENSES = [
    ("ФОТ", 158.4, 42.0, 46.5, 48.2, 51.5),
    ("Инфраструктура", 63.1, 16.2, 18.0, 18.4, 19.8),
    ("Логистика", 55.6, 14.1, 15.7, 16.4, 17.8),
    ("Маркетинг", 36.4, 9.2, 10.6, 11.2, 12.0),
]
_REV_2025 = 408.1
_EXP_2025 = 313.5
_NP_2025 = 70.2
_NP_2026 = 86.2
_PLAN_REV_2027 = 560.0
_PLAN_EBITDA_2027 = 137.2

_VBA_STUB_SOURCE = (
    'Attribute VB_Name = "ReportHelper"\r\n'
    "Sub FormatReport()\r\n"
    "' Arca QA inert formatting helper stub (no-op)\r\n"
    "End Sub\r\n"
)


# ---------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------


def _fmt_ru(value: float, digits: int = 1) -> str:
    return f"{value:.{digits}f}".replace(".", ",")


def _xml_esc(text: str) -> str:
    return xml_escape(text, {'"': "&quot;", "'": "&apos;"})


def _write_zip(path: Path, parts: Sequence[Tuple[str, bytes]]) -> None:
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        for name, data in parts:
            info = zipfile.ZipInfo(name, date_time=_ZIP_DATE_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            zf.writestr(info, data)


def _core_props(title: str, subject: str, description: str) -> bytes:
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<cp:coreProperties'
        ' xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"'
        ' xmlns:dc="http://purl.org/dc/elements/1.1/"'
        ' xmlns:dcterms="http://purl.org/dc/terms/"'
        ' xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">\n'
        f"  <dc:title>{_xml_esc(title)}</dc:title>\n"
        f"  <dc:subject>{_xml_esc(subject)}</dc:subject>\n"
        "  <dc:creator>Финансовый отдел ООО «Ромашка»</dc:creator>\n"
        f"  <dc:description>{_xml_esc(description)}</dc:description>\n"
        "  <cp:lastModifiedBy>Финансовый отдел ООО «Ромашка»</cp:lastModifiedBy>\n"
        f'  <dcterms:created xsi:type="dcterms:W3CDTF">{_DOC_TIMESTAMP}</dcterms:created>\n'
        f'  <dcterms:modified xsi:type="dcterms:W3CDTF">{_DOC_TIMESTAMP}</dcterms:modified>\n'
        "</cp:coreProperties>\n"
    )
    return xml.encode("utf-8")


def _app_props(application: str, extra_xml: str = "") -> bytes:
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"'
        ' xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">\n'
        f"  <Application>{_xml_esc(application)}</Application>\n"
        f"  <Company>{_xml_esc(_COMPANY)}</Company>\n"
        f"{extra_xml}"
        "</Properties>\n"
    )
    return xml.encode("utf-8")


def _office_theme() -> bytes:
    xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="ArcaNeutral">
  <a:themeElements>
    <a:clrScheme name="Arca">
      <a:dk1><a:srgbClr val="{_SLATE}"/></a:dk1>
      <a:lt1><a:srgbClr val="{_WHITE}"/></a:lt1>
      <a:dk2><a:srgbClr val="{_TEAL_DARK}"/></a:dk2>
      <a:lt2><a:srgbClr val="{_BG}"/></a:lt2>
      <a:accent1><a:srgbClr val="{_TEAL}"/></a:accent1>
      <a:accent2><a:srgbClr val="{_TEAL_MINT}"/></a:accent2>
      <a:accent3><a:srgbClr val="{_MUTED}"/></a:accent3>
      <a:accent4><a:srgbClr val="2C7A7B"/></a:accent4>
      <a:accent5><a:srgbClr val="627D98"/></a:accent5>
      <a:accent6><a:srgbClr val="9FB3C8"/></a:accent6>
      <a:hlink><a:srgbClr val="{_TEAL}"/></a:hlink>
      <a:folHlink><a:srgbClr val="{_TEAL_DARK}"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="ArcaFonts">
      <a:majorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>
      <a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="ArcaFmt">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
      </a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>
"""
    return xml.encode("utf-8")


# ---------------------------------------------------------------------------
# 1. romashka-finance-2026.pptx (Clean)
# ---------------------------------------------------------------------------


def _pptx_rect(
    shape_id: int,
    name: str,
    x: int,
    y: int,
    cx: int,
    cy: int,
    fill: Optional[str] = None,
    line_color: Optional[str] = None,
    line_w: int = 12700,
    paragraphs: Sequence[Tuple[str, int, str, bool, str]] = (),
    anchor: str = "t",
    inset_lr: int = 140000,
    inset_tb: int = 90000,
) -> str:
    """Build a native OOXML `<p:sp>` rectangle with optional text paragraphs.

    Each paragraph tuple is `(text, size_hundredths_pt, hex_color, bold, algn)`.
    """
    fill_xml = (
        f'<a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>' if fill else "<a:noFill/>"
    )
    if line_color:
        ln_xml = (
            f'<a:ln w="{line_w}">'
            f'<a:solidFill><a:srgbClr val="{line_color}"/></a:solidFill>'
            "</a:ln>"
        )
    else:
        ln_xml = "<a:ln><a:noFill/></a:ln>"

    p_xml_parts: List[str] = []
    for text, sz, color, bold, algn in paragraphs:
        b_attr = ' b="1"' if bold else ""
        p_xml_parts.append(
            f'<a:p><a:pPr algn="{algn}" spcAft="40000"/>'
            f'<a:r><a:rPr lang="ru-RU" sz="{sz}"{b_attr} dirty="0">'
            f'<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>'
            f'<a:latin typeface="Calibri"/>'
            f"</a:rPr><a:t>{_xml_esc(text)}</a:t></a:r>"
            "</a:p>"
        )
    tx_xml = ""
    if p_xml_parts:
        tx_xml = (
            "<p:txBody>"
            f'<a:bodyPr wrap="square" lIns="{inset_lr}" rIns="{inset_lr}"'
            f' tIns="{inset_tb}" bIns="{inset_tb}" anchor="{anchor}"/>'
            "<a:lstStyle/>"
            f'{"".join(p_xml_parts)}'
            "</p:txBody>"
        )
    return (
        "<p:sp>"
        "<p:nvSpPr>"
        f'<p:cNvPr id="{shape_id}" name="{_xml_esc(name)}"/>'
        "<p:cNvSpPr/><p:nvPr/>"
        "</p:nvSpPr>"
        "<p:spPr>"
        f'<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
        '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
        f"{fill_xml}{ln_xml}"
        "</p:spPr>"
        f"{tx_xml}"
        "</p:sp>"
    )


def _pptx_slide_shell(bg_hex: str, shapes: Sequence[str]) -> bytes:
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
        ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
        ' xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">\n'
        "<p:cSld>\n"
        f'<p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bg_hex}"/></a:solidFill>'
        "<a:effectLst/></p:bgPr></p:bg>\n"
        "<p:spTree>\n"
        '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\n'
        "<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/>"
        "<a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\n"
        f'{"".join(shapes)}\n'
        "</p:spTree>\n"
        "</p:cSld>\n"
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\n"
        "</p:sld>\n"
    )
    return xml.encode("utf-8")


def _pptx_header_footer(title: str, slide_num: int, next_id: int) -> Tuple[List[str], int]:
    sid = next_id
    shapes = [
        _pptx_rect(sid, "TopAccent", 0, 0, 12192000, 91440, fill=_TEAL),
        _pptx_rect(
            sid + 1,
            "HeaderTitle",
            685800,
            320040,
            9500000,
            600000,
            paragraphs=[(title, 2600, _SLATE, True, "l")],
            anchor="ctr",
            inset_lr=0,
            inset_tb=0,
        ),
        _pptx_rect(sid + 2, "HeaderRule", 685800, 990000, 10820400, 19050, fill=_BORDER),
        _pptx_rect(
            sid + 3,
            "FooterLeft",
            685800,
            6360000,
            7000000,
            320000,
            paragraphs=[(f"{_COMPANY}  |  {_REPORT_TITLE}", 1000, _MUTED, False, "l")],
            anchor="ctr",
            inset_lr=0,
            inset_tb=0,
        ),
        _pptx_rect(
            sid + 4,
            "FooterRight",
            10200000,
            6360000,
            1306200,
            320000,
            paragraphs=[(f"{slide_num} / 4", 1000, _MUTED, False, "r")],
            anchor="ctr",
            inset_lr=0,
            inset_tb=0,
        ),
    ]
    return shapes, sid + 5


def _pptx_table_cell(
    text: str,
    fill: str,
    color: str,
    bold: bool = False,
    sz: int = 1250,
    algn: str = "l",
) -> str:
    b_attr = ' b="1"' if bold else ""
    border = (
        f'<a:lnL w="6350"><a:solidFill><a:srgbClr val="{_BORDER}"/></a:solidFill></a:lnL>'
        f'<a:lnR w="6350"><a:solidFill><a:srgbClr val="{_BORDER}"/></a:solidFill></a:lnR>'
        f'<a:lnT w="6350"><a:solidFill><a:srgbClr val="{_BORDER}"/></a:solidFill></a:lnT>'
        f'<a:lnB w="6350"><a:solidFill><a:srgbClr val="{_BORDER}"/></a:solidFill></a:lnB>'
    )
    return (
        "<a:tc>"
        "<a:txBody><a:bodyPr/><a:lstStyle/>"
        f'<a:p><a:pPr algn="{algn}"/>'
        f'<a:r><a:rPr lang="ru-RU" sz="{sz}"{b_attr} dirty="0">'
        f'<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>'
        '<a:latin typeface="Calibri"/>'
        f"</a:rPr><a:t>{_xml_esc(text)}</a:t></a:r></a:p>"
        "</a:txBody>"
        f'<a:tcPr marL="100000" marR="100000" marT="60000" marB="60000" anchor="ctr">'
        f'{border}<a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>'
        "</a:tcPr>"
        "</a:tc>"
    )


def _build_slide1() -> bytes:
    shapes = [
        _pptx_rect(2, "LeftBand", 0, 0, 4200000, 6858000, fill=_SLATE),
        _pptx_rect(3, "TealStripe", 4200000, 0, 114300, 6858000, fill=_TEAL),
        _pptx_rect(4, "MintBar", 685800, 2100000, 914400, 76200, fill=_TEAL_MINT),
        _pptx_rect(
            5,
            "BrandLabel",
            685800,
            2340000,
            2900000,
            900000,
            paragraphs=[
                (_COMPANY, 2600, _WHITE, True, "l"),
                ("Годовой обзор результатов", 1300, _TEAL_MINT, False, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        ),
        _pptx_rect(
            6,
            "CoverMeta",
            685800,
            5550000,
            2900000,
            600000,
            paragraphs=[
                ("Отчётный период: январь — декабрь 2026", 1050, _BORDER, False, "l"),
                ("Валюта: российский рубль (млн руб.)", 1050, _BORDER, False, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        ),
        _pptx_rect(
            7,
            "MainTitle",
            4950000,
            2150000,
            6500000,
            1500000,
            paragraphs=[
                (_REPORT_TITLE, 3800, _SLATE, True, "l"),
                (_REPORT_SUBTITLE, 1600, _MUTED, False, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        ),
        _pptx_rect(8, "Divider", 4950000, 3950000, 5600000, 19050, fill=_BORDER),
        _pptx_rect(
            9,
            "CoverSummary",
            4950000,
            4200000,
            6200000,
            1000000,
            paragraphs=[
                ("Выручка 482,4 млн руб.  •  EBITDA 114,8 млн руб.", 1500, _TEAL, True, "l"),
                ("Рентабельность EBITDA 23,8%  •  Чистая прибыль 86,2 млн руб.", 1350, _MUTED, False, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        ),
    ]
    return _pptx_slide_shell(_BG, shapes)


def _build_slide2() -> bytes:
    shapes, sid = _pptx_header_footer("Ключевые показатели 2026", 2, 2)
    kpis = [
        ("Выручка", "482,4 млн руб.", "+18,2% к 2025 году (408,1 млн руб.)", _TEAL),
        ("EBITDA", "114,8 млн руб.", "+21,4% к 2025 году (94,6 млн руб.)", _TEAL_DARK),
        ("Рентабельность", "23,8%", "+0,6 п.п. к уровню 2025 года (23,2%)", _TEAL),
        ("Чистая прибыль", "86,2 млн руб.", "+22,8% к 2025 году (70,2 млн руб.)", _SLATE),
    ]
    card_w = 5240000
    card_h = 1920000
    gap_x = 340400
    gap_y = 320000
    base_x = 685800
    base_y = 1480000
    for idx, (label, metric, note, accent) in enumerate(kpis):
        col = idx % 2
        row = idx // 2
        x = base_x + col * (card_w + gap_x)
        y = base_y + row * (card_h + gap_y)
        shapes.append(
            _pptx_rect(sid, f"CardBg{idx}", x, y, card_w, card_h, fill=_WHITE, line_color=_BORDER)
        )
        shapes.append(_pptx_rect(sid + 1, f"CardAccent{idx}", x, y, 95250, card_h, fill=accent))
        shapes.append(
            _pptx_rect(
                sid + 2,
                f"CardText{idx}",
                x + 280000,
                y + 220000,
                card_w - 420000,
                card_h - 400000,
                paragraphs=[
                    (label, 1400, _MUTED, False, "l"),
                    (metric, 3400, _SLATE, True, "l"),
                    (note, 1200, _TEAL, False, "l"),
                ],
                anchor="ctr",
                inset_lr=0,
                inset_tb=0,
            )
        )
        sid += 3
    shapes.append(
        _pptx_rect(
            sid,
            "SummaryStrip",
            base_x,
            5780000,
            10820400,
            400000,
            fill=_TEAL_SOFT,
            paragraphs=[
                (
                    "Операционные расходы за 2026 год составили 367,6 млн руб. (+17,3% к 2025 году), "
                    "что ниже темпа роста выручки.",
                    1200,
                    _SLATE,
                    False,
                    "l",
                )
            ],
            anchor="ctr",
            inset_lr=180000,
            inset_tb=40000,
        )
    )
    return _pptx_slide_shell(_BG, shapes)


def _build_slide3() -> bytes:
    shapes, sid = _pptx_header_footer("Квартальная динамика Q1–Q4 2026", 3, 2)
    # Left panel: native OOXML table
    headers = ["Квартал", "Выручка", "Расходы", "EBITDA"]
    col_widths = [1500000, 1260000, 1260000, 1260000]
    rows_xml: List[str] = []
    hdr_cells = "".join(
        _pptx_table_cell(h, _TEAL, _WHITE, bold=True, sz=1200, algn="l" if i == 0 else "r")
        for i, h in enumerate(headers)
    )
    rows_xml.append(f'<a:tr h="480000">{hdr_cells}</a:tr>')
    total_rev = 0.0
    total_exp = 0.0
    for idx, (q, rev, exp) in enumerate(_QUARTERS):
        ebitda = rev - exp
        total_rev += rev
        total_exp += exp
        bg = _WHITE if idx % 2 == 0 else _BG
        cells = (
            _pptx_table_cell(q, bg, _SLATE, bold=True, algn="l")
            + _pptx_table_cell(_fmt_ru(rev), bg, _SLATE, algn="r")
            + _pptx_table_cell(_fmt_ru(exp), bg, _MUTED, algn="r")
            + _pptx_table_cell(_fmt_ru(ebitda), bg, _TEAL_DARK, bold=True, algn="r")
        )
        rows_xml.append(f'<a:tr h="500000">{cells}</a:tr>')
    total_ebitda = total_rev - total_exp
    tot_cells = (
        _pptx_table_cell("Итого 2026", _TEAL_SOFT, _SLATE, bold=True, algn="l")
        + _pptx_table_cell(_fmt_ru(total_rev), _TEAL_SOFT, _SLATE, bold=True, algn="r")
        + _pptx_table_cell(_fmt_ru(total_exp), _TEAL_SOFT, _SLATE, bold=True, algn="r")
        + _pptx_table_cell(_fmt_ru(total_ebitda), _TEAL_SOFT, _TEAL_DARK, bold=True, algn="r")
    )
    rows_xml.append(f'<a:tr h="520000">{tot_cells}</a:tr>')
    grid = "".join(f'<a:gridCol w="{w}"/>' for w in col_widths)
    tbl_xml = (
        "<p:graphicFrame>"
        "<p:nvGraphicFramePr>"
        f'<p:cNvPr id="{sid}" name="QuarterlyTable"/>'
        '<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr>'
        "<p:nvPr/>"
        "</p:nvGraphicFramePr>"
        '<p:xfrm><a:off x="685800" y="1680000"/><a:ext cx="5280000" cy="3000000"/></p:xfrm>'
        '<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
        f'<a:tbl><a:tblPr firstRow="1"/><a:tblGrid>{grid}</a:tblGrid>{"".join(rows_xml)}</a:tbl>'
        "</a:graphicData></a:graphic>"
        "</p:graphicFrame>"
    )
    sid += 1
    shapes.append(tbl_xml)
    shapes.append(
        _pptx_rect(
            sid,
            "TableCaption",
            685800,
            4850000,
            5280000,
            520000,
            paragraphs=[
                ("Единицы измерения: млн руб. (без НДС).", 1100, _MUTED, False, "l"),
                ("Рост выручки от Q1 к Q4 составил +30,0%.", 1200, _TEAL, True, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        )
    )
    sid += 1

    # Right panel: native vector bar chart drawn with clean rectangles
    panel_x, panel_y, panel_w, panel_h = 6360000, 1480000, 5146200, 4420000
    shapes.append(
        _pptx_rect(sid, "ChartCard", panel_x, panel_y, panel_w, panel_h, fill=_WHITE, line_color=_BORDER)
    )
    sid += 1
    shapes.append(
        _pptx_rect(
            sid,
            "ChartTitle",
            panel_x + 260000,
            panel_y + 180000,
            panel_w - 520000,
            420000,
            paragraphs=[("Выручка по кварталам, млн руб.", 1400, _SLATE, True, "l")],
            inset_lr=0,
            inset_tb=0,
        )
    )
    sid += 1
    axis_y = panel_y + 3580000
    max_bar_h = 2480000
    max_val = 150.0
    shapes.append(
        _pptx_rect(sid, "ChartAxis", panel_x + 320000, axis_y, panel_w - 640000, 19050, fill=_SLATE)
    )
    sid += 1
    bar_colors = ["2C7A7B", _TEAL, _TEAL_DARK, _SLATE]
    bar_w = 780000
    step_x = 1120000
    start_bar_x = panel_x + 480000
    for idx, (q, rev, _exp) in enumerate(_QUARTERS):
        bh = int(round((rev / max_val) * max_bar_h))
        bx = start_bar_x + idx * step_x
        by = axis_y - bh
        shapes.append(
            _pptx_rect(sid, f"Bar{idx}", bx, by, bar_w, bh, fill=bar_colors[idx])
        )
        shapes.append(
            _pptx_rect(
                sid + 1,
                f"BarVal{idx}",
                bx - 60000,
                by - 320000,
                bar_w + 120000,
                280000,
                paragraphs=[(_fmt_ru(rev), 1200, _SLATE, True, "ctr")],
                anchor="b",
                inset_lr=0,
                inset_tb=0,
            )
        )
        shapes.append(
            _pptx_rect(
                sid + 2,
                f"BarLbl{idx}",
                bx - 60000,
                axis_y + 80000,
                bar_w + 120000,
                320000,
                paragraphs=[(q.split()[0], 1200, _MUTED, True, "ctr")],
                anchor="t",
                inset_lr=0,
                inset_tb=0,
            )
        )
        sid += 3

    return _pptx_slide_shell(_BG, shapes)


def _build_slide4() -> bytes:
    shapes, sid = _pptx_header_footer("Структура расходов и прогноз 2027", 4, 2)
    # Left panel: horizontal expense bars
    lx, ly, lw, lh = 685800, 1480000, 6200000, 4420000
    shapes.append(_pptx_rect(sid, "ExpCard", lx, ly, lw, lh, fill=_WHITE, line_color=_BORDER))
    sid += 1
    shapes.append(
        _pptx_rect(
            sid,
            "ExpHeading",
            lx + 280000,
            ly + 200000,
            lw - 560000,
            400000,
            paragraphs=[("Операционные расходы 2026: 367,6 млн руб.", 1500, _SLATE, True, "l")],
            inset_lr=0,
            inset_tb=0,
        )
    )
    sid += 1
    total_exp = sum(sum(row[2:]) for row in _EXPENSES)
    bar_track_w = 5600000
    colors = [_TEAL, _TEAL_DARK, "2C7A7B", "627D98"]
    row_y = ly + 860000
    for idx, row in enumerate(_EXPENSES):
        name = row[0]
        amount = sum(row[2:])
        share = (amount / total_exp) * 100.0
        fill_w = int(round(bar_track_w * (amount / total_exp)))
        shapes.append(
            _pptx_rect(
                sid,
                f"ExpLabel{idx}",
                lx + 280000,
                row_y,
                3400000,
                300000,
                paragraphs=[(name, 1300, _SLATE, True, "l")],
                inset_lr=0,
                inset_tb=0,
            )
        )
        shapes.append(
            _pptx_rect(
                sid + 1,
                f"ExpVal{idx}",
                lx + 3680000,
                row_y,
                2200000,
                300000,
                paragraphs=[(f"{_fmt_ru(amount)} млн ({_fmt_ru(share)}%)", 1200, _MUTED, False, "r")],
                inset_lr=0,
                inset_tb=0,
            )
        )
        shapes.append(
            _pptx_rect(sid + 2, f"ExpTrack{idx}", lx + 280000, row_y + 340000, bar_track_w, 240000, fill=_BG)
        )
        shapes.append(
            _pptx_rect(sid + 3, f"ExpFill{idx}", lx + 280000, row_y + 340000, fill_w, 240000, fill=colors[idx])
        )
        sid += 4
        row_y += 820000

    # Right panel: 2027 Outlook card
    rx, ry, rw, rh = 7200000, 1480000, 4306200, 4420000
    shapes.append(_pptx_rect(sid, "PlanCard", rx, ry, rw, rh, fill=_SLATE))
    shapes.append(_pptx_rect(sid + 1, "PlanAccent", rx, ry, rw, 95250, fill=_TEAL_MINT))
    shapes.append(
        _pptx_rect(
            sid + 2,
            "PlanContent",
            rx + 320000,
            ry + 360000,
            rw - 640000,
            rh - 640000,
            paragraphs=[
                ("Прогноз на 2027 год", 1600, _TEAL_MINT, True, "l"),
                ("План выручки", 1250, _BORDER, False, "l"),
                (f"{_fmt_ru(_PLAN_REV_2027)} млн руб.", 3200, _WHITE, True, "l"),
                ("+16,1% к фактической выручке 2026 года", 1150, _TEAL_MINT, False, "l"),
                ("Целевая EBITDA", 1250, _BORDER, False, "l"),
                (f"{_fmt_ru(_PLAN_EBITDA_2027)} млн руб.", 2400, _WHITE, True, "l"),
                ("Целевая рентабельность: 24,5%", 1150, _BORDER, False, "l"),
                ("Приоритеты: автоматизация логистики, развитие B2B-канала и контроль доли ФОТ.", 1150, _BORDER, False, "l"),
            ],
            inset_lr=0,
            inset_tb=0,
        )
    )
    return _pptx_slide_shell(_BG, shapes)


def generate_pptx(out_path: Path) -> None:
    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/presProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presProps+xml"/>
  <Override PartName="/ppt/viewProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml"/>
  <Override PartName="/ppt/tableStyles.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide3.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide4.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>
""".encode("utf-8")

    root_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>
""".encode("utf-8")

    presentation_xml = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
  xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
  saveSubsetFonts="1">
  <p:sldMasterIdLst>
    <p:sldMasterId id="2147483648" r:id="rId1"/>
  </p:sldMasterIdLst>
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId2"/>
    <p:sldId id="257" r:id="rId3"/>
    <p:sldId id="258" r:id="rId4"/>
    <p:sldId id="259" r:id="rId5"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>
""".encode("utf-8")

    pres_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide3.xml"/>
  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide4.xml"/>
  <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/presProps" Target="presProps.xml"/>
  <Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/viewProps" Target="viewProps.xml"/>
  <Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
  <Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles" Target="tableStyles.xml"/>
</Relationships>
""".encode("utf-8")

    pres_props = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<p:presentationPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
        ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
        ' xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>\n'
    ).encode("utf-8")

    view_props = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<p:viewPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
        ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
        ' xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>\n'
    ).encode("utf-8")

    table_styles = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
        ' def="{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"/>\n'
    ).encode("utf-8")

    slide_master = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
  xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst>
    <p:sldLayoutId id="2147483649" r:id="rId1"/>
  </p:sldLayoutIdLst>
  <p:txStyles>
    <p:titleStyle/>
    <p:bodyStyle/>
    <p:otherStyle/>
  </p:txStyles>
</p:sldMaster>
""".encode("utf-8")

    slide_master_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>
""".encode("utf-8")

    slide_layout = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
  xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
  type="blank" preserve="1">
  <p:cSld name="Blank">
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>
""".encode("utf-8")

    slide_layout_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>
""".encode("utf-8")

    slide_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>
""".encode("utf-8")

    parts = [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("docProps/core.xml", _core_props(f"{_COMPANY} — {_REPORT_TITLE}", "Презентация", "Демо-презентация Arca QA (Clean).")),
        ("docProps/app.xml", _app_props("Arca Demo Generator", "  <Slides>4</Slides>\n  <PresentationFormat>Widescreen</PresentationFormat>\n")),
        ("ppt/presentation.xml", presentation_xml),
        ("ppt/_rels/presentation.xml.rels", pres_rels),
        ("ppt/presProps.xml", pres_props),
        ("ppt/viewProps.xml", view_props),
        ("ppt/tableStyles.xml", table_styles),
        ("ppt/theme/theme1.xml", _office_theme()),
        ("ppt/slideMasters/slideMaster1.xml", slide_master),
        ("ppt/slideMasters/_rels/slideMaster1.xml.rels", slide_master_rels),
        ("ppt/slideLayouts/slideLayout1.xml", slide_layout),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", slide_layout_rels),
        ("ppt/slides/slide1.xml", _build_slide1()),
        ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
        ("ppt/slides/slide2.xml", _build_slide2()),
        ("ppt/slides/_rels/slide2.xml.rels", slide_rels),
        ("ppt/slides/slide3.xml", _build_slide3()),
        ("ppt/slides/_rels/slide3.xml.rels", slide_rels),
        ("ppt/slides/slide4.xml", _build_slide4()),
        ("ppt/slides/_rels/slide4.xml.rels", slide_rels),
    ]
    _write_zip(out_path, parts)


# ---------------------------------------------------------------------------
# 2. romashka-finance-2026.xlsx (Clean)
# ---------------------------------------------------------------------------


class _SharedStrings:
    def __init__(self) -> None:
        self._items: List[str] = []
        self._index: Dict[str, int] = {}

    def add(self, text: str) -> int:
        if text not in self._index:
            self._index[text] = len(self._items)
            self._items.append(text)
        return self._index[text]

    def to_xml(self) -> bytes:
        n = len(self._items)
        entries = "".join(f"<si><t>{_xml_esc(s)}</t></si>" for s in self._items)
        xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
            f' count="{n}" uniqueCount="{n}">{entries}</sst>\n'
        )
        return xml.encode("utf-8")


def _xlsx_styles() -> bytes:
    # cellXfs indices:
    # 0: default
    # 1: title (14pt bold slate)
    # 2: subtitle (10pt muted)
    # 3: table header (bold white on teal, bordered)
    # 4: text cell (bordered)
    # 5: text bold total (bold slate on soft teal, bordered)
    # 6: number #,##0.0 (bordered)
    # 7: number #,##0.0 bold total (soft teal, bordered)
    # 8: percent 0.0% (bordered)
    # 9: percent 0.0% bold total (soft teal, bordered)
    # 10: number header right-aligned bold white on teal
    xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="#,##0.0"/>
    <numFmt numFmtId="165" formatCode="0.0%"/>
  </numFmts>
  <fonts count="5">
    <font><sz val="11"/><color rgb="FF{_SLATE}"/><name val="Calibri"/></font>
    <font><b/><sz val="15"/><color rgb="FF{_SLATE}"/><name val="Calibri"/></font>
    <font><sz val="10"/><color rgb="FF{_MUTED}"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><color rgb="FF{_WHITE}"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><color rgb="FF{_SLATE}"/><name val="Calibri"/></font>
  </fonts>
  <fills count="4">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF{_TEAL}"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF{_TEAL_SOFT}"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FF{_BORDER}"/></left>
      <right style="thin"><color rgb="FF{_BORDER}"/></right>
      <top style="thin"><color rgb="FF{_BORDER}"/></top>
      <bottom style="thin"><color rgb="FF{_BORDER}"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="11">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="0" fontId="2" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="0" fontId="3" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="0" fontId="4" fillId="3" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="164" fontId="4" fillId="3" borderId="1" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="4" fillId="3" borderId="1" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="3" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
  </cellXfs>
  <cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>
"""
    return xml.encode("utf-8")


def _cell_str(ref: str, sst: _SharedStrings, text: str, style: int) -> str:
    idx = sst.add(text)
    return f'<c r="{ref}" s="{style}" t="s"><v>{idx}</v></c>'


def _cell_num(ref: str, val: float, style: int) -> str:
    return f'<c r="{ref}" s="{style}"><v>{val:.6g}</v></c>'


def _cell_formula(ref: str, formula: str, cached: float, style: int) -> str:
    return f'<c r="{ref}" s="{style}"><f>{_xml_esc(formula)}</f><v>{cached:.9f}</v></c>'


def _sheet_xml(cols: Sequence[float], rows: Sequence[Tuple[int, float, Sequence[str]]], active: bool = False) -> bytes:
    sel = ' tabSelected="1"' if active else ""
    cols_xml = "".join(
        f'<col min="{i}" max="{i}" width="{w}" customWidth="1"/>'
        for i, w in enumerate(cols, start=1)
    )
    rows_xml = "".join(
        f'<row r="{r}" ht="{ht}" customHeight="1">{"".join(cells)}</row>'
        for r, ht, cells in rows
    )
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">\n'
        f"  <sheetViews><sheetView{sel} workbookViewId=\"0\"/></sheetViews>\n"
        f"  <cols>{cols_xml}</cols>\n"
        f"  <sheetData>{rows_xml}</sheetData>\n"
        "</worksheet>\n"
    )
    return xml.encode("utf-8")


def generate_xlsx(out_path: Path) -> None:
    sst = _SharedStrings()

    # Sheet 1: Сводка 2026
    rev_2026 = sum(q[1] for q in _QUARTERS)
    exp_2026 = sum(q[2] for q in _QUARTERS)
    ebitda_2025 = _REV_2025 - _EXP_2025
    ebitda_2026 = rev_2026 - exp_2026
    margin_2025 = ebitda_2025 / _REV_2025
    margin_2026 = ebitda_2026 / rev_2026

    s1_rows = [
        (1, 26, [_cell_str("A1", sst, f"{_COMPANY} — {_REPORT_TITLE}", 1)]),
        (2, 18, [_cell_str("A2", sst, "Сводные показатели (млн руб., если не указано иное)", 2)]),
        (
            4,
            24,
            [
                _cell_str("A4", sst, "Показатель", 3),
                _cell_str("B4", sst, "2025", 10),
                _cell_str("C4", sst, "2026", 10),
                _cell_str("D4", sst, "Изменение", 10),
            ],
        ),
        (
            5,
            20,
            [
                _cell_str("A5", sst, "Выручка", 4),
                _cell_num("B5", _REV_2025, 6),
                _cell_formula("C5", "'По кварталам'!B9", rev_2026, 6),
                _cell_formula("D5", "(C5-B5)/B5", (rev_2026 - _REV_2025) / _REV_2025, 8),
            ],
        ),
        (
            6,
            20,
            [
                _cell_str("A6", sst, "Операционные расходы", 4),
                _cell_num("B6", _EXP_2025, 6),
                _cell_formula("C6", "Расходы!G9", exp_2026, 6),
                _cell_formula("D6", "(C6-B6)/B6", (exp_2026 - _EXP_2025) / _EXP_2025, 8),
            ],
        ),
        (
            7,
            22,
            [
                _cell_str("A7", sst, "EBITDA", 5),
                _cell_formula("B7", "B5-B6", ebitda_2025, 7),
                _cell_formula("C7", "C5-C6", ebitda_2026, 7),
                _cell_formula("D7", "(C7-B7)/B7", (ebitda_2026 - ebitda_2025) / ebitda_2025, 9),
            ],
        ),
        (
            8,
            20,
            [
                _cell_str("A8", sst, "Рентабельность EBITDA", 4),
                _cell_formula("B8", "B7/B5", margin_2025, 8),
                _cell_formula("C8", "C7/C5", margin_2026, 8),
                _cell_formula("D8", "C8-B8", margin_2026 - margin_2025, 8),
            ],
        ),
        (
            9,
            20,
            [
                _cell_str("A9", sst, "Чистая прибыль", 4),
                _cell_num("B9", _NP_2025, 6),
                _cell_num("C9", _NP_2026, 6),
                _cell_formula("D9", "(C9-B9)/B9", (_NP_2026 - _NP_2025) / _NP_2025, 8),
            ],
        ),
        (
            11,
            20,
            [
                _cell_str("A11", sst, "План выручки на 2027 год", 5),
                _cell_num("B11", 0.0, 6),
                _cell_num("C11", _PLAN_REV_2027, 7),
                _cell_formula("D11", "(C11-C5)/C5", (_PLAN_REV_2027 - rev_2026) / rev_2026, 9),
            ],
        ),
    ]
    sheet1 = _sheet_xml([32, 16, 16, 16], s1_rows, active=True)

    # Sheet 2: По кварталам
    s2_rows = [
        (1, 26, [_cell_str("A1", sst, "Квартальная динамика 2026 года", 1)]),
        (2, 18, [_cell_str("A2", sst, "Выручка, расходы и EBITDA по кварталам (млн руб.)", 2)]),
        (
            4,
            24,
            [
                _cell_str("A4", sst, "Квартал", 3),
                _cell_str("B4", sst, "Выручка", 10),
                _cell_str("C4", sst, "Расходы", 10),
                _cell_str("D4", sst, "EBITDA", 10),
                _cell_str("E4", sst, "Рентабельность", 10),
            ],
        ),
    ]
    for i, (q, rev, exp) in enumerate(_QUARTERS):
        r = 5 + i
        eb = rev - exp
        s2_rows.append(
            (
                r,
                20,
                [
                    _cell_str(f"A{r}", sst, q, 4),
                    _cell_num(f"B{r}", rev, 6),
                    _cell_num(f"C{r}", exp, 6),
                    _cell_formula(f"D{r}", f"B{r}-C{r}", eb, 6),
                    _cell_formula(f"E{r}", f"D{r}/B{r}", eb / rev, 8),
                ],
            )
        )
    s2_rows.append(
        (
            9,
            22,
            [
                _cell_str("A9", sst, "Итого 2026", 5),
                _cell_formula("B9", "SUM(B5:B8)", rev_2026, 7),
                _cell_formula("C9", "SUM(C5:C8)", exp_2026, 7),
                _cell_formula("D9", "SUM(D5:D8)", ebitda_2026, 7),
                _cell_formula("E9", "D9/B9", ebitda_2026 / rev_2026, 9),
            ],
        )
    )
    sheet2 = _sheet_xml([18, 16, 16, 16, 18], s2_rows)

    # Sheet 3: Расходы
    s3_rows = [
        (1, 26, [_cell_str("A1", sst, "Структура операционных расходов", 1)]),
        (2, 18, [_cell_str("A2", sst, "Сравнение 2025 и квартальной разбивки 2026 (млн руб.)", 2)]),
        (
            4,
            24,
            [
                _cell_str("A4", sst, "Статья расходов", 3),
                _cell_str("B4", sst, "2025", 10),
                _cell_str("C4", sst, "Q1 2026", 10),
                _cell_str("D4", sst, "Q2 2026", 10),
                _cell_str("E4", sst, "Q3 2026", 10),
                _cell_str("F4", sst, "Q4 2026", 10),
                _cell_str("G4", sst, "Итого 2026", 10),
            ],
        ),
    ]
    for i, (name, e25, q1, q2, q3, q4) in enumerate(_EXPENSES):
        r = 5 + i
        row_sum = q1 + q2 + q3 + q4
        s3_rows.append(
            (
                r,
                20,
                [
                    _cell_str(f"A{r}", sst, name, 4),
                    _cell_num(f"B{r}", e25, 6),
                    _cell_num(f"C{r}", q1, 6),
                    _cell_num(f"D{r}", q2, 6),
                    _cell_num(f"E{r}", q3, 6),
                    _cell_num(f"F{r}", q4, 6),
                    _cell_formula(f"G{r}", f"SUM(C{r}:F{r})", row_sum, 6),
                ],
            )
        )
    q_totals = [sum(row[col] for row in _EXPENSES) for col in range(1, 6)]
    s3_rows.append(
        (
            9,
            22,
            [
                _cell_str("A9", sst, "Итого расходы", 5),
                _cell_formula("B9", "SUM(B5:B8)", q_totals[0], 7),
                _cell_formula("C9", "SUM(C5:C8)", q_totals[1], 7),
                _cell_formula("D9", "SUM(D5:D8)", q_totals[2], 7),
                _cell_formula("E9", "SUM(E5:E8)", q_totals[3], 7),
                _cell_formula("F9", "SUM(F5:F8)", q_totals[4], 7),
                _cell_formula("G9", "SUM(G5:G8)", exp_2026, 7),
            ],
        )
    )
    sheet3 = _sheet_xml([26, 14, 14, 14, 14, 14, 16], s3_rows)

    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
  <Override PartName="/xl/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet3.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>
""".encode("utf-8")

    root_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>
""".encode("utf-8")

    workbook_xml = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <workbookPr/>
  <sheets>
    <sheet name="Сводка 2026" sheetId="1" r:id="rId1"/>
    <sheet name="По кварталам" sheetId="2" r:id="rId2"/>
    <sheet name="Расходы" sheetId="3" r:id="rId3"/>
  </sheets>
  <calcPr calcId="191029"/>
</workbook>
""".encode("utf-8")

    wb_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet3.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
  <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
</Relationships>
""".encode("utf-8")

    parts = [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("docProps/core.xml", _core_props(f"{_COMPANY} — {_REPORT_TITLE}", "Таблица", "Демо-таблица Arca QA (Clean).")),
        ("docProps/app.xml", _app_props("Arca Demo Generator")),
        ("xl/workbook.xml", workbook_xml),
        ("xl/_rels/workbook.xml.rels", wb_rels),
        ("xl/styles.xml", _xlsx_styles()),
        ("xl/sharedStrings.xml", sst.to_xml()),
        ("xl/theme/theme1.xml", _office_theme()),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", sheet2),
        ("xl/worksheets/sheet3.xml", sheet3),
    ]
    _write_zip(out_path, parts)


# ---------------------------------------------------------------------------
# 3 & 4. romashka-finance-2026.docx (Clean) and -macro-demo.docm
# ---------------------------------------------------------------------------


def _w_p(text: str, style: Optional[str] = None, bold: bool = False, color: Optional[str] = None) -> str:
    ppr = f'<w:pPr><w:pStyle w:val="{style}"/></w:pPr>' if style else ""
    rpr_parts: List[str] = []
    if bold:
        rpr_parts.append("<w:b/>")
    if color:
        rpr_parts.append(f'<w:color w:val="{color}"/>')
    rpr = f'<w:rPr>{"".join(rpr_parts)}</w:rPr>' if rpr_parts else ""
    return f'<w:p>{ppr}<w:r>{rpr}<w:t xml:space="preserve">{_xml_esc(text)}</w:t></w:r></w:p>'


def _w_tbl(headers: Sequence[str], rows: Sequence[Sequence[str]], col_widths: Sequence[int]) -> str:
    borders = (
        f'<w:tblBorders>'
        f'<w:top w:val="single" w:sz="4" w:color="{_BORDER}"/>'
        f'<w:bottom w:val="single" w:sz="6" w:color="{_TEAL}"/>'
        f'<w:left w:val="single" w:sz="4" w:color="{_BORDER}"/>'
        f'<w:right w:val="single" w:sz="4" w:color="{_BORDER}"/>'
        f'<w:insideH w:val="single" w:sz="4" w:color="{_BORDER}"/>'
        f'<w:insideV w:val="single" w:sz="4" w:color="{_BORDER}"/>'
        "</w:tblBorders>"
    )
    total_w = sum(col_widths)
    grid = "".join(f'<w:gridCol w:w="{w}"/>' for w in col_widths)

    def cell(text: str, width: int, fill: Optional[str], color: str, bold: bool, right: bool) -> str:
        shd = f'<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>' if fill else ""
        jc = '<w:jc w:val="right"/>' if right else '<w:jc w:val="left"/>'
        b = "<w:b/>" if bold else ""
        return (
            f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{shd}'
            "<w:tcMar><w:top w:w=\"90\" w:type=\"dxa\"/><w:bottom w:w=\"90\" w:type=\"dxa\"/>"
            "<w:left w:w=\"120\" w:type=\"dxa\"/><w:right w:w=\"120\" w:type=\"dxa\"/></w:tcMar>"
            "</w:tcPr>"
            f'<w:p><w:pPr>{jc}</w:pPr><w:r><w:rPr>{b}<w:sz w:val="20"/><w:color w:val="{color}"/></w:rPr>'
            f'<w:t xml:space="preserve">{_xml_esc(text)}</w:t></w:r></w:p></w:tc>'
        )

    hdr_tr = "<w:tr>" + "".join(
        cell(h, col_widths[i], _TEAL, _WHITE, True, i > 0) for i, h in enumerate(headers)
    ) + "</w:tr>"
    body_trs: List[str] = []
    for r_idx, row in enumerate(rows):
        is_total = row[0].startswith("Итого") or row[0] == "EBITDA"
        fill = _TEAL_SOFT if is_total else (_BG if r_idx % 2 == 1 else _WHITE)
        body_trs.append(
            "<w:tr>"
            + "".join(
                cell(val, col_widths[i], fill, _SLATE, is_total or i == 0, i > 0)
                for i, val in enumerate(row)
            )
            + "</w:tr>"
        )
    return (
        "<w:tbl>"
        f'<w:tblPr><w:tblW w:w="{total_w}" w:type="dxa"/>{borders}</w:tblPr>'
        f"<w:tblGrid>{grid}</w:tblGrid>"
        f'{hdr_tr}{"".join(body_trs)}'
        "</w:tbl>"
    )


def _word_styles_xml() -> bytes:
    xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:color w:val="{_SLATE}"/></w:rPr></w:rPrDefault>
    <w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="264" w:lineRule="auto"/></w:pPr></w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/>
    <w:pPr><w:spacing w:before="80" w:after="120"/><w:pBdr><w:bottom w:val="single" w:sz="12" w:space="6" w:color="{_TEAL}"/></w:pBdr></w:pPr>
    <w:rPr><w:b/><w:sz w:val="36"/><w:color w:val="{_SLATE}"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/>
    <w:pPr><w:spacing w:before="240" w:after="100"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="26"/><w:color w:val="{_TEAL_DARK}"/></w:rPr>
  </w:style>
</w:styles>
"""
    return xml.encode("utf-8")


def _word_document_xml(include_hidden_qa_note: bool) -> bytes:
    rev_2026 = sum(q[1] for q in _QUARTERS)
    exp_2026 = sum(q[2] for q in _QUARTERS)
    eb_2025 = _REV_2025 - _EXP_2025
    eb_2026 = rev_2026 - exp_2026

    body_parts = [
        _w_p(f"{_COMPANY} — {_REPORT_TITLE}", style="Heading1"),
        _w_p(_REPORT_SUBTITLE, color=_MUTED),
        _w_p("1. Краткое резюме", style="Heading2"),
        _w_p(
            "В 2026 году компания продолжила устойчивый рост операционных показателей. "
            "Выручка увеличилась на 18,2% и достигла 482,4 млн руб., EBITDA выросла на 21,4% "
            "до 114,8 млн руб. (рентабельность 23,8%). Чистая прибыль составила 86,2 млн руб."
        ),
        _w_p("2. Финансовые результаты 2025–2026 гг.", style="Heading2"),
        _w_tbl(
            ["Показатель (млн руб.)", "2025", "2026", "Изменение"],
            [
                ["Выручка", _fmt_ru(_REV_2025), _fmt_ru(rev_2026), "+18,2%"],
                ["Операционные расходы", _fmt_ru(_EXP_2025), _fmt_ru(exp_2026), "+17,3%"],
                ["EBITDA", _fmt_ru(eb_2025), _fmt_ru(eb_2026), "+21,4%"],
                ["Рентабельность EBITDA", "23,2%", "23,8%", "+0,6 п.п."],
                ["Чистая прибыль", _fmt_ru(_NP_2025), _fmt_ru(_NP_2026), "+22,8%"],
            ],
            [3600, 1800, 1800, 2100],
        ),
        _w_p("3. Квартальная динамика 2026 года", style="Heading2"),
        _w_tbl(
            ["Квартал", "Выручка", "Расходы", "EBITDA"],
            [
                [q, _fmt_ru(r), _fmt_ru(e), _fmt_ru(r - e)]
                for q, r, e in _QUARTERS
            ]
            + [["Итого 2026", _fmt_ru(rev_2026), _fmt_ru(exp_2026), _fmt_ru(eb_2026)]],
            [3000, 2100, 2100, 2100],
        ),
        _w_p("4. Прогноз на 2027 год", style="Heading2"),
        _w_p(
            "Базовый план выручки на 2027 год составляет 560,0 млн руб. (+16,1% к уровню 2026 года) "
            "при целевой EBITDA 137,2 млн руб. (24,5%). Основные направления инвестиций: автоматизация "
            "логистики, обновление инфраструктуры и развитие B2B-продаж."
        ),
    ]
    if include_hidden_qa_note:
        body_parts.append(
            "<w:p><w:r><w:rPr><w:vanish/></w:rPr>"
            '<w:t xml:space="preserve">Служебная заметка (скрытый текст для проверки рентгена)</w:t>'
            "</w:r></w:p>"
        )

    sect_pr = (
        '<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>'
        '<w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr>'
    )
    xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
        ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">\n'
        f'  <w:body>{"".join(body_parts)}{sect_pr}</w:body>\n'
        "</w:document>\n"
    )
    return xml.encode("utf-8")


# ---------------------------------------------------------------------------
# Minimal MS-OVBA + OLE2/CFB v3 writer (pure stdlib)
# ---------------------------------------------------------------------------

_CFB_SIG = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"
_CFB_SECTOR = 512
_CFB_MINI = 64
_CFB_CUTOFF = 4096
_ENDOFCHAIN = 0xFFFFFFFE
_FREESECT = 0xFFFFFFFF
_FATSECT = 0xFFFFFFFD
_NOSTREAM = 0xFFFFFFFF


def _ms_ovba_compress(raw: bytes) -> bytes:
    """Compress bytes into a valid MS-OVBA container (signature 0x01, 0xB000 chunks).

    Uses literal-only token groups (flags byte 0x00) inside standard MS-OVBA
    compressed chunks so every conforming parser (Arca, Office, oletools)
    decompresses the exact original byte sequence.
    """
    if not raw:
        raise ValueError("MS-OVBA payload must be non-empty")
    out = bytearray([0x01])
    # Up to 3000 literal bytes per chunk -> at most 3375 encoded bytes (< 4096).
    for start in range(0, len(raw), 3000):
        piece = raw[start : start + 3000]
        body = bytearray()
        for i in range(0, len(piece), 8):
            body.append(0x00)  # all 8 tokens are literal bytes
            body.extend(piece[i : i + 8])
        header = 0xB000 | (len(body) - 1)
        out.extend(struct.pack("<H", header))
        out.extend(body)
    return bytes(out)


def _vba_dir_stream(module_name: str = "ReportHelper") -> bytes:
    def rec(rec_id: int, payload: bytes) -> bytes:
        return struct.pack("<HI", rec_id, len(payload)) + payload

    name_ascii = module_name.encode("ascii")
    name_utf16 = module_name.encode("utf-16-le")
    parts = [
        rec(0x0001, struct.pack("<I", 1)),  # SYSKIND = Win32
        rec(0x0003, struct.pack("<H", 1252)),  # CODEPAGE = 1252
        rec(0x0004, b"VBAProject"),  # PROJECTNAME
        struct.pack("<HIIH", 0x0009, 4, 1, 0),  # PROJECTVERSION (fixed 10-byte payload)
        rec(0x000F, struct.pack("<H", 1)),  # MODULES count
        rec(0x0019, name_ascii),  # MODULENAME
        rec(0x0047, name_utf16),  # MODULENAMEUNICODE
        rec(0x001A, name_ascii),  # MODULESTREAMNAME
        rec(0x0032, name_utf16),  # MODULESTREAMNAMEUNICODE
        rec(0x0031, struct.pack("<I", 0)),  # MODULEOFFSET = 0
        rec(0x002B, b""),  # MODULE_TERMINATOR
        rec(0x0010, b""),  # PROJECT_TERMINATOR
    ]
    return _ms_ovba_compress(b"".join(parts))


@dataclass
class _CfbEntry:
    name: str
    kind: int  # 1=storage, 2=stream, 5=root
    left: int = _NOSTREAM
    right: int = _NOSTREAM
    child: int = _NOSTREAM
    start: int = _ENDOFCHAIN
    size: int = 0
    data: Optional[bytes] = None

    def to_bytes(self) -> bytes:
        if self.kind == 0:
            buf = bytearray(128)
            struct.pack_into("<III", buf, 68, _NOSTREAM, _NOSTREAM, _NOSTREAM)
            return bytes(buf)
        enc = (self.name + "\x00").encode("utf-16-le")
        if len(enc) > 64:
            raise ValueError(f"CFB entry name too long: {self.name}")
        buf = bytearray(128)
        buf[: len(enc)] = enc
        struct.pack_into("<H", buf, 64, len(enc))
        buf[66] = self.kind
        buf[67] = 1  # black node
        struct.pack_into("<III", buf, 68, self.left, self.right, self.child)
        struct.pack_into("<IQ", buf, 116, self.start, self.size)
        return bytes(buf)


def _cfb_sort_key(name: str) -> Tuple[int, str]:
    return (len(name.encode("utf-16-le")) // 2, name.upper())


def _build_balanced_bst(indices: Sequence[int], entries: Sequence[_CfbEntry]) -> int:
    if not indices:
        return _NOSTREAM
    mid = len(indices) // 2
    idx = indices[mid]
    entries[idx].left = _build_balanced_bst(indices[:mid], entries)
    entries[idx].right = _build_balanced_bst(indices[mid + 1 :], entries)
    return idx


def _append_chain(buf: bytearray, fat: List[int], data: bytes, unit: int) -> None:
    start = len(buf) // unit
    padded = bytearray(data)
    rem = len(padded) % unit
    if rem:
        padded.extend(b"\x00" * (unit - rem))
    count = len(padded) // unit
    buf.extend(padded)
    for i in range(count - 1):
        fat.append(start + i + 1)
    fat.append(_ENDOFCHAIN)


def _build_vba_project_bin() -> bytes:
    """Build a minimal, strictly valid OLE2/CFB v3 `vbaProject.bin`."""
    project_ini = (
        'ID="{00000000-0000-0000-0000-000000000001}"\r\n'
        "Module=ReportHelper\r\n"
        'Name="VBAProject"\r\n'
    ).encode("ascii")
    dir_stream = _vba_dir_stream("ReportHelper")
    module_stream = _ms_ovba_compress(_VBA_STUB_SOURCE.encode("ascii"))

    # Directory entries: 0=Root Entry, 1=VBA, 2=PROJECT, 3=dir, 4=ReportHelper
    entries = [
        _CfbEntry("Root Entry", 5),
        _CfbEntry("VBA", 1),
        _CfbEntry("PROJECT", 2, data=project_ini),
        _CfbEntry("dir", 2, data=dir_stream),
        _CfbEntry("ReportHelper", 2, data=module_stream),
    ]
    vba_children = sorted([3, 4], key=lambda i: _cfb_sort_key(entries[i].name))
    entries[1].child = _build_balanced_bst(vba_children, entries)
    root_children = sorted([1, 2], key=lambda i: _cfb_sort_key(entries[i].name))
    entries[0].child = _build_balanced_bst(root_children, entries)

    regular = bytearray()
    mini = bytearray()
    fat: List[int] = []
    mini_fat: List[int] = []

    for e in entries[1:]:
        if e.data is None:
            continue
        e.size = len(e.data)
        if e.size == 0:
            e.start = _ENDOFCHAIN
        elif e.size < _CFB_CUTOFF:
            e.start = len(mini) // _CFB_MINI
            _append_chain(mini, mini_fat, e.data, _CFB_MINI)
        else:
            e.start = len(regular) // _CFB_SECTOR
            _append_chain(regular, fat, e.data, _CFB_SECTOR)

    if mini:
        entries[0].start = len(regular) // _CFB_SECTOR
        entries[0].size = len(mini)
        _append_chain(regular, fat, bytes(mini), _CFB_SECTOR)

    if mini_fat:
        first_mini_fat = len(regular) // _CFB_SECTOR
        mf_bytes = bytearray(struct.pack(f"<{len(mini_fat)}I", *mini_fat))
        while len(mf_bytes) % _CFB_SECTOR:
            mf_bytes.extend(struct.pack("<I", _FREESECT))
        num_mini_fat = len(mf_bytes) // _CFB_SECTOR
        _append_chain(regular, fat, bytes(mf_bytes), _CFB_SECTOR)
    else:
        first_mini_fat = _ENDOFCHAIN
        num_mini_fat = 0

    dir_bytes = bytearray()
    for e in entries:
        dir_bytes.extend(e.to_bytes())
    unused = _CfbEntry("", 0).to_bytes()
    while len(dir_bytes) % _CFB_SECTOR:
        dir_bytes.extend(unused)
    first_dir = len(regular) // _CFB_SECTOR
    _append_chain(regular, fat, bytes(dir_bytes), _CFB_SECTOR)

    data_sectors = len(regular) // _CFB_SECTOR
    n_fat = 1
    while n_fat * (_CFB_SECTOR // 4) < data_sectors + n_fat:
        n_fat += 1
    fat_start = data_sectors
    fat.extend([_FATSECT] * n_fat)
    while len(fat) < n_fat * (_CFB_SECTOR // 4):
        fat.append(_FREESECT)

    header = bytearray(_CFB_SECTOR)
    header[:8] = _CFB_SIG
    struct.pack_into("<HHHHH", header, 24, 0x003E, 3, 0xFFFE, 9, 6)
    struct.pack_into(
        "<IIIIIIIII",
        header,
        40,
        0,  # num dir sectors (v3 = 0)
        n_fat,
        first_dir,
        0,  # transaction signature
        _CFB_CUTOFF,
        first_mini_fat,
        num_mini_fat,
        _ENDOFCHAIN,  # first DIFAT
        0,  # num DIFAT
    )
    for i in range(109):
        val = fat_start + i if i < n_fat else _FREESECT
        struct.pack_into("<I", header, 76 + i * 4, val)

    fat_bytes = struct.pack(f"<{len(fat)}I", *fat)
    return bytes(header) + bytes(regular) + fat_bytes


def _generate_word(out_path: Path, macro_demo: bool) -> None:
    if macro_demo:
        main_ct = "application/vnd.ms-word.document.macroEnabled.main+xml"
        extra_ct = '  <Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/>\n'
        doc_rels_extra = (
            '  <Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject"'
            ' Target="vbaProject.bin"/>\n'
            '  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"'
            f' Target="{_TRACKER_PIXEL_URL}" TargetMode="External"/>\n'
        )
        desc = "Демо-документ с инертной заглушкой VBA и внешним пикселем (.invalid) для QA."
    else:
        main_ct = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
        extra_ct = ""
        doc_rels_extra = ""
        desc = "Демо-документ Arca QA (Clean)."

    content_types = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">\n'
        '  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>\n'
        '  <Default Extension="xml" ContentType="application/xml"/>\n'
        f"{extra_ct}"
        '  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>\n'
        '  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>\n'
        f'  <Override PartName="/word/document.xml" ContentType="{main_ct}"/>\n'
        '  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>\n'
        '  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>\n'
        '  <Override PartName="/word/fontTable.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"/>\n'
        '  <Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>\n'
        "</Types>\n"
    ).encode("utf-8")

    root_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>
""".encode("utf-8")

    doc_rels = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">\n'
        '  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>\n'
        '  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>\n'
        '  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="fontTable.xml"/>\n'
        '  <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>\n'
        f"{doc_rels_extra}"
        "</Relationships>\n"
    ).encode("utf-8")

    settings_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">\n'
        '  <w:defaultTabStop w:val="708"/>\n'
        "</w:settings>\n"
    ).encode("utf-8")

    font_table_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">\n'
        '  <w:font w:name="Calibri"><w:family w:val="swiss"/></w:font>\n'
        "</w:fonts>\n"
    ).encode("utf-8")

    parts: List[Tuple[str, bytes]] = [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("docProps/core.xml", _core_props(f"{_COMPANY} — {_REPORT_TITLE}", "Отчёт", desc)),
        ("docProps/app.xml", _app_props("Arca Demo Generator")),
        ("word/document.xml", _word_document_xml(include_hidden_qa_note=macro_demo)),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/styles.xml", _word_styles_xml()),
        ("word/settings.xml", settings_xml),
        ("word/fontTable.xml", font_table_xml),
        ("word/theme/theme1.xml", _office_theme()),
    ]
    if macro_demo:
        parts.append(("word/vbaProject.bin", _build_vba_project_bin()))
    _write_zip(out_path, parts)


# ---------------------------------------------------------------------------
# 5. romashka-xray-pdf-demo.pdf (ActiveContentNeutralized — inert QA markers)
# ---------------------------------------------------------------------------


def _pdf_esc(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def _pdf_text(font: str, size: int, x: float, y: float, text: str, rgb: Tuple[float, float, float]) -> str:
    r, g, b = rgb
    return (
        f"q {r:.3f} {g:.3f} {b:.3f} rg BT /{font} {size} Tf "
        f"{x:.1f} {y:.1f} Td ({_pdf_esc(text)}) Tj ET Q\n"
    )


def _pdf_rect(x: float, y: float, w: float, h: float, rgb: Tuple[float, float, float]) -> str:
    r, g, b = rgb
    return f"q {r:.3f} {g:.3f} {b:.3f} rg {x:.1f} {y:.1f} {w:.1f} {h:.1f} re f Q\n"


def generate_pdf(out_path: Path) -> None:
    teal = (0.043, 0.420, 0.388)
    teal_soft = (0.902, 0.949, 0.941)
    slate = (0.067, 0.094, 0.110)
    muted = (0.322, 0.376, 0.427)
    white = (1.0, 1.0, 1.0)
    border = (0.847, 0.878, 0.898)

    # Page 1: Executive Summary & KPI table (A4 595 x 842)
    p1 = [
        _pdf_rect(0, 742, 595, 100, teal),
        _pdf_text("F2", 22, 48, 796, "OOO Romashka - Financial Report 2026", white),
        _pdf_text("F1", 11, 48, 768, "Prepared by Finance Department, December 2026  |  Benign Arca QA Demo", white),
        _pdf_text("F2", 14, 48, 696, "1. Key Performance Indicators (2026)", slate),
        _pdf_rect(48, 678, 499, 1.5, border),
    ]
    kpis = [
        ("Revenue", "482.4M RUB", "+18.2% YoY (2025: 408.1M)"),
        ("EBITDA", "114.8M RUB", "+21.4% YoY (2025: 94.6M)"),
        ("EBITDA Margin", "23.8%", "+0.6 pp YoY (2025: 23.2%)"),
        ("Net Profit", "86.2M RUB", "+22.8% YoY (2025: 70.2M)"),
        ("Operating Expenses", "367.6M RUB", "+17.3% YoY (2025: 313.5M)"),
        ("2027 Revenue Plan", "560.0M RUB", "Target EBITDA: 137.2M (24.5%)"),
    ]
    y = 636.0
    p1.append(_pdf_rect(48, y, 499, 28, teal))
    p1.append(_pdf_text("F2", 10, 60, y + 10, "Metric", white))
    p1.append(_pdf_text("F2", 10, 235, y + 10, "2026 Value", white))
    p1.append(_pdf_text("F2", 10, 355, y + 10, "Comparison / Note", white))
    y -= 28
    for idx, (m, v, note) in enumerate(kpis):
        if idx % 2 == 1:
            p1.append(_pdf_rect(48, y, 499, 28, teal_soft))
        p1.append(_pdf_rect(48, y, 499, 0.7, border))
        p1.append(_pdf_text("F2", 10, 60, y + 10, m, slate))
        p1.append(_pdf_text("F2", 10, 235, y + 10, v, slate))
        p1.append(_pdf_text("F1", 10, 355, y + 10, note, muted))
        y -= 28

    p1.append(_pdf_text("F2", 14, 48, 392, "2. Executive Summary", slate))
    p1.append(_pdf_rect(48, 376, 499, 1.5, border))
    p1.append(_pdf_text("F1", 11, 48, 348, "Revenue grew 18.2% in 2026, outpacing operating expense growth of 17.3%.", slate))
    p1.append(_pdf_text("F1", 11, 48, 328, "All quarterly targets were met with steady EBITDA margin expansion from", slate))
    p1.append(_pdf_text("F1", 11, 48, 308, "21.8% in Q1 to 25.4% in Q4. This PDF includes harmless inert QA markers.", slate))

    # Reserved .invalid reference link box
    p1.append(_pdf_rect(48, 120, 340, 24, teal_soft))
    p1.append(_pdf_text("F1", 10, 58, 128, "QA Reference Link: https://tracker.invalid/report", teal))
    p1.append(_pdf_text("F1", 9, 48, 42, "OOO Romashka  |  Financial Report 2026  |  Page 1 of 2", muted))
    stream1 = "".join(p1).encode("ascii")

    # Page 2: Quarterly Dynamics & Expense Structure
    p2 = [
        _pdf_rect(0, 790, 595, 52, teal),
        _pdf_text("F2", 16, 48, 810, "Quarterly Dynamics & Expense Structure (2026)", white),
        _pdf_text("F2", 13, 48, 742, "3. Quarterly Revenue (M RUB)", slate),
        _pdf_rect(48, 728, 499, 1.5, border),
    ]
    q_data = [("Q1", 104.2, 81.5), ("Q2", 118.6, 90.8), ("Q3", 124.1, 94.2), ("Q4", 135.5, 101.1)]
    base_y = 510.0
    p2.append(_pdf_rect(60, base_y, 460, 1.2, slate))
    for i, (qlbl, rev, exp) in enumerate(q_data):
        bx = 96 + i * 108
        bh = (rev / 150.0) * 165.0
        p2.append(_pdf_rect(bx, base_y, 56, bh, teal))
        p2.append(_pdf_text("F2", 10, bx + 10, base_y + bh + 6, f"{rev:.1f}", slate))
        p2.append(_pdf_text("F2", 10, bx + 18, base_y - 16, qlbl, slate))
        p2.append(_pdf_text("F1", 8, bx + 2, base_y - 30, f"EBITDA {rev - exp:.1f}", muted))

    p2.append(_pdf_text("F2", 13, 48, 424, "4. Operating Expense Breakdown (367.6M RUB)", slate))
    p2.append(_pdf_rect(48, 410, 499, 1.5, border))
    exp_items = [
        ("Payroll", 188.2, 51.2),
        ("Infrastructure", 72.4, 19.7),
        ("Logistics", 64.0, 17.4),
        ("Marketing", 43.0, 11.7),
    ]
    ey = 368.0
    for name, amt, pct in exp_items:
        bar_w = (pct / 100.0) * 320.0
        p2.append(_pdf_text("F2", 10, 48, ey + 6, name, slate))
        p2.append(_pdf_rect(155, ey + 2, 320, 14, teal_soft))
        p2.append(_pdf_rect(155, ey + 2, bar_w, 14, teal))
        p2.append(_pdf_text("F1", 9, 485, ey + 6, f"{amt:.1f}M ({pct:.1f}%)", muted))
        ey -= 36

    p2.append(_pdf_rect(48, 128, 499, 64, teal_soft))
    p2.append(_pdf_text("F2", 10, 62, 170, "Arca X-Ray Benign QA Marker Summary", slate))
    p2.append(_pdf_text("F1", 9, 62, 154, "1. Hex-encoded name token /J#61vaScript with inert comment string (no execution).", muted))
    p2.append(_pdf_text("F1", 9, 62, 140, "2. Non-numeric /FontMatrix marker + reserved https://tracker.invalid/report link.", muted))
    p2.append(_pdf_text("F1", 9, 48, 42, "OOO Romashka  |  Financial Report 2026  |  Page 2 of 2", muted))
    stream2 = "".join(p2).encode("ascii")

    # Assemble PDF 1.4 objects with exact xref offsets
    objects: List[bytes] = [
        # 1: Catalog
        b"<< /Type /Catalog /Pages 2 0 R >>",
        # 2: Pages
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        # 3: Page 1 (includes benign Link annotation to tracker.invalid)
        (
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
            b"/Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> "
            b"/Annots [9 0 R] /Contents 7 0 R >>"
        ),
        # 4: Page 2
        (
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
            b"/Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> "
            b"/Contents 8 0 R >>"
        ),
        # 5: Helvetica Regular
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        # 6: Helvetica Bold
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
        # 7: Page 1 content stream
        f"<< /Length {len(stream1)} >>\nstream\n".encode("ascii") + stream1 + b"\nendstream",
        # 8: Page 2 content stream
        f"<< /Length {len(stream2)} >>\nstream\n".encode("ascii") + stream2 + b"\nendstream",
        # 9: Link annotation (reserved .invalid domain)
        (
            b"<< /Type /Annot /Subtype /Link /Rect [48 120 388 144] /Border [0 0 0] "
            b"/A << /Type /Action /S /URI /URI ("
            + _TRACKER_PDF_URL.encode("ascii")
            + b") >> >>"
        ),
        # 10: Inert hex-obfuscated JavaScript action marker (NOT referenced by OpenAction)
        b"<< /Type /Action /S /J#61vaScript /JS (/* Arca QA benign marker */) >>",
        # 11: Inert non-numeric FontMatrix marker (standalone QA descriptor, unused by text rendering)
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FontMatrix [0.001 0 0 0.001 0 (qa-marker)] >>",
        # 12: Info dictionary
        (
            b"<< /Title (OOO Romashka - Financial Report 2026) "
            b"/Author (Finance Department) "
            b"/Subject (Arca X-Ray Benign QA Demo) "
            b"/Creator (Arca Demo Generator) >>"
        ),
    ]

    buf = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets: List[int] = [0]
    for obj_num, body in enumerate(objects, start=1):
        offsets.append(len(buf))
        buf.extend(f"{obj_num} 0 obj\n".encode("ascii"))
        buf.extend(body)
        buf.extend(b"\nendobj\n")

    xref_pos = len(buf)
    buf.extend(f"xref\n0 {len(objects) + 1}\n".encode("ascii"))
    buf.extend(b"0000000000 65535 f \n")
    for off in offsets[1:]:
        buf.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    buf.extend(
        (
            f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R /Info 12 0 R >>\n"
            f"startxref\n{xref_pos}\n%%EOF\n"
        ).encode("ascii")
    )
    out_path.write_bytes(bytes(buf))


# ---------------------------------------------------------------------------
# 6. mms-photo-exif-demo.jpg (APP1 Exif GPS Moscow + pure-stdlib JPEG fallback)
# ---------------------------------------------------------------------------

# Standard JPEG Annex K luminance & chrominance quantization tables
_Q_LUMA = [
    16, 11, 10, 16, 24, 40, 51, 61,
    12, 12, 14, 19, 26, 58, 60, 55,
    14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77,
    24, 35, 55, 64, 81, 104, 113, 92,
    49, 64, 78, 87, 103, 121, 120, 101,
    72, 92, 95, 98, 112, 100, 103, 99,
]

_Q_CHROMA = [
    17, 18, 24, 47, 99, 99, 99, 99,
    18, 21, 26, 66, 99, 99, 99, 99,
    24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
]

_ZIGZAG = [
    0, 1, 8, 16, 9, 2, 3, 10,
    17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34,
    27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36,
    29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46,
    53, 60, 61, 54, 47, 55, 62, 63,
]

# Standard Annex K Huffman tables (bits[1..16], values)
_DC_LUMA_BITS = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]
_DC_LUMA_VALS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
_DC_CHROMA_BITS = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0]
_DC_CHROMA_VALS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]

_AC_LUMA_BITS = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125]
_AC_LUMA_VALS = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7,
    0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5,
    0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2,
    0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
]

_AC_CHROMA_BITS = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119]
_AC_CHROMA_VALS = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0,
    0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26,
    0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
    0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3,
    0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA,
    0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    0xF9, 0xFA,
]

_COS_TABLE = [
    [math.cos(((2 * x + 1) * u * math.pi) / 16.0) for x in range(8)]
    for u in range(8)
]


def _build_huff_codes(bits: Sequence[int], vals: Sequence[int]) -> Dict[int, Tuple[int, int]]:
    codes: Dict[int, Tuple[int, int]] = {}
    code = 0
    idx = 0
    for length, count in enumerate(bits, start=1):
        for _ in range(count):
            codes[vals[idx]] = (code, length)
            code += 1
            idx += 1
        code <<= 1
    return codes


def _vli(val: int) -> Tuple[int, int]:
    if val == 0:
        return (0, 0)
    if val > 0:
        bits = val.bit_length()
        return (bits, val)
    bits = (-val).bit_length()
    return (bits, val + (1 << bits) - 1)


class _BitWriter:
    def __init__(self) -> None:
        self.buf = bytearray()
        self.acc = 0
        self.nbits = 0

    def write(self, code: int, length: int) -> None:
        self.acc = (self.acc << length) | (code & ((1 << length) - 1))
        self.nbits += length
        while self.nbits >= 8:
            self.nbits -= 8
            byte = (self.acc >> self.nbits) & 0xFF
            self.buf.append(byte)
            if byte == 0xFF:
                self.buf.append(0x00)

    def flush(self) -> bytes:
        if self.nbits > 0:
            pad = 8 - self.nbits
            self.write((1 << pad) - 1, pad)
        return bytes(self.buf)


def _dct_quant_zigzag(block: Sequence[float], qtable: Sequence[int]) -> List[int]:
    # Separable 2D DCT-II
    tmp = [0.0] * 64
    for y in range(8):
        row = y * 8
        for u in range(8):
            cu = 1.0 / math.sqrt(2.0) if u == 0 else 1.0
            s = sum(block[row + x] * _COS_TABLE[u][x] for x in range(8))
            tmp[row + u] = 0.5 * cu * s
    coeff = [0] * 64
    for u in range(8):
        for v in range(8):
            cv = 1.0 / math.sqrt(2.0) if v == 0 else 1.0
            s = sum(tmp[y * 8 + u] * _COS_TABLE[v][y] for y in range(8))
            val = 0.5 * cv * s
            coeff[v * 8 + u] = int(round(val / qtable[v * 8 + u]))
    return [coeff[idx] for idx in _ZIGZAG]


def _encode_block(
    zz: Sequence[int],
    prev_dc: int,
    dc_codes: Dict[int, Tuple[int, int]],
    ac_codes: Dict[int, Tuple[int, int]],
    bw: _BitWriter,
) -> int:
    diff = zz[0] - prev_dc
    size, bits = _vli(diff)
    c, l = dc_codes[size]
    bw.write(c, l)
    if size:
        bw.write(bits, size)

    last_nz = 63
    while last_nz > 0 and zz[last_nz] == 0:
        last_nz -= 1
    zeros = 0
    for i in range(1, last_nz + 1):
        val = zz[i]
        if val == 0:
            zeros += 1
            if zeros == 16:
                c, l = ac_codes[0xF0]  # ZRL
                bw.write(c, l)
                zeros = 0
        else:
            sz, b = _vli(val)
            sym = (zeros << 4) | sz
            c, l = ac_codes[sym]
            bw.write(c, l)
            bw.write(b, sz)
            zeros = 0
    if last_nz < 63:
        c, l = ac_codes[0x00]  # EOB
        bw.write(c, l)
    return zz[0]


def _render_demo_pixel(x: int, y: int, w: int, h: int) -> Tuple[int, int, int]:
    """Crisp geometric Arca-themed card image in pure math (RGB)."""
    # Header band (top 22%)
    if y < int(h * 0.22):
        if x < int(w * 0.14):
            return (0x4F, 0xD1, 0xC5)  # mint accent corner
        return (0x0B, 0x6B, 0x63)  # Arca teal
    # Thin slate divider
    if y < int(h * 0.24):
        return (0x11, 0x18, 0x1C)
    # 4 geometric rising bars inside neutral frame
    pad_x = int(w * 0.14)
    bar_area_w = w - 2 * pad_x
    base_y = int(h * 0.84)
    max_bar_h = int(h * 0.48)
    heights = [0.64, 0.78, 0.84, 0.96]
    colors = [(0x2C, 0x7A, 0x7B), (0x0B, 0x6B, 0x63), (0x08, 0x50, 0x4A), (0x11, 0x18, 0x1C)]
    if base_y <= y < base_y + 3 and pad_x <= x < w - pad_x:
        return (0x11, 0x18, 0x1C)
    slot_w = bar_area_w // 4
    if pad_x <= x < pad_x + slot_w * 4 and y < base_y:
        idx = (x - pad_x) // slot_w
        local_x = (x - pad_x) % slot_w
        if int(slot_w * 0.16) <= local_x < int(slot_w * 0.84):
            bar_top = base_y - int(max_bar_h * heights[idx])
            if y >= bar_top:
                return colors[idx]
    return (0xF7, 0xF8, 0xF9)


def _jpeg_stdlib_baseline(width: int = 160, height: int = 104) -> bytes:
    """Pure-stdlib baseline DCT JPEG encoder (YCbCr 4:4:4)."""
    dc_l = _build_huff_codes(_DC_LUMA_BITS, _DC_LUMA_VALS)
    dc_c = _build_huff_codes(_DC_CHROMA_BITS, _DC_CHROMA_VALS)
    ac_l = _build_huff_codes(_AC_LUMA_BITS, _AC_LUMA_VALS)
    ac_c = _build_huff_codes(_AC_CHROMA_BITS, _AC_CHROMA_VALS)

    bw = _BitWriter()
    prev_y = prev_cb = prev_cr = 0
    for by in range(0, height, 8):
        for bx in range(0, width, 8):
            yb: List[float] = []
            cbb: List[float] = []
            crb: List[float] = []
            for dy in range(8):
                for dx in range(8):
                    r, g, b = _render_demo_pixel(bx + dx, by + dy, width, height)
                    yb.append((0.299 * r + 0.587 * g + 0.114 * b) - 128.0)
                    cbb.append(-0.168736 * r - 0.331264 * g + 0.5 * b)
                    crb.append(0.5 * r - 0.418688 * g - 0.081312 * b)
            prev_y = _encode_block(_dct_quant_zigzag(yb, _Q_LUMA), prev_y, dc_l, ac_l, bw)
            prev_cb = _encode_block(_dct_quant_zigzag(cbb, _Q_CHROMA), prev_cb, dc_c, ac_c, bw)
            prev_cr = _encode_block(_dct_quant_zigzag(crb, _Q_CHROMA), prev_cr, dc_c, ac_c, bw)

    def seg(marker: int, payload: bytes) -> bytes:
        return struct.pack(">BBH", 0xFF, marker, len(payload) + 2) + payload

    out = bytearray(b"\xFF\xD8")  # SOI
    out.extend(seg(0xE0, b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"))  # APP0 JFIF
    out.extend(seg(0xDB, bytes([0]) + bytes(_Q_LUMA[i] for i in _ZIGZAG)))
    out.extend(seg(0xDB, bytes([1]) + bytes(_Q_CHROMA[i] for i in _ZIGZAG)))
    sof0 = struct.pack(">BHHB", 8, height, width, 3) + bytes(
        [1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]
    )
    out.extend(seg(0xC0, sof0))
    out.extend(seg(0xC4, bytes([0x00]) + bytes(_DC_LUMA_BITS) + bytes(_DC_LUMA_VALS)))
    out.extend(seg(0xC4, bytes([0x10]) + bytes(_AC_LUMA_BITS) + bytes(_AC_LUMA_VALS)))
    out.extend(seg(0xC4, bytes([0x01]) + bytes(_DC_CHROMA_BITS) + bytes(_DC_CHROMA_VALS)))
    out.extend(seg(0xC4, bytes([0x11]) + bytes(_AC_CHROMA_BITS) + bytes(_AC_CHROMA_VALS)))
    sos = bytes([3, 1, 0x00, 2, 0x11, 3, 0x11, 0x00, 0x3F, 0x00])
    out.extend(seg(0xDA, sos))
    out.extend(bw.flush())
    out.extend(b"\xFF\xD9")  # EOI
    return bytes(out)


def _jpeg_pil_graphic() -> bytes:
    """Render a sharper anti-aliased geometric card graphic when PIL is available."""
    w, h = 640, 400
    img = Image.new("RGB", (w, h), (0xF7, 0xF8, 0xF9))
    draw = ImageDraw.Draw(img)
    # Header band
    draw.rectangle([0, 0, w, 86], fill=(0x0B, 0x6B, 0x63))
    draw.rectangle([0, 0, 18, 86], fill=(0x4F, 0xD1, 0xC5))
    draw.rectangle([0, 86, w, 92], fill=(0x11, 0x18, 0x1C))
    # Subtle geometric brand dots & lines (no system-font dependency)
    draw.rectangle([48, 36, 196, 44], fill=(0xFF, 0xFF, 0xFF))
    draw.rectangle([48, 52, 134, 58], fill=(0x4F, 0xD1, 0xC5))
    draw.ellipse([w - 78, 25, w - 42, 61], outline=(0x4F, 0xD1, 0xC5), width=4)
    # Card frame & chart bars
    draw.rectangle([52, 126, w - 52, h - 42], fill=(0xFF, 0xFF, 0xFF), outline=(0xD8, 0xE0, 0xE5), width=2)
    draw.rectangle([96, 326, w - 96, 330], fill=(0x11, 0x18, 0x1C))
    bars = [
        (120, 102, (0x2C, 0x7A, 0x7B)),
        (228, 128, (0x0B, 0x6B, 0x63)),
        (336, 142, (0x08, 0x50, 0x4A)),
        (444, 168, (0x11, 0x18, 0x1C)),
    ]
    for bx, bh, color in bars:
        draw.rectangle([bx, 326 - bh, bx + 72, 326], fill=color)
        draw.rectangle([bx, 326 - bh, bx + 72, 326 - bh + 5], fill=(0x4F, 0xD1, 0xC5))
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=88)
    return buf.getvalue()


def _build_exif_app1() -> bytes:
    """Build a valid APP1 Exif segment (little-endian TIFF) with GPS Moscow.

    Tags in IFD0: Make=TestCam, Model=QA-1, Orientation=1, Software=ArcaDemo,
    ExifIFDPointer, GPSInfoIFDPointer.
    Tags in GPS IFD: GPSVersionID=2.3.0.0, 55.7558 N, 37.6173 E.
    """
    make = b"TestCam\x00"
    model = b"QA-1\x00"
    software = b"ArcaDemo\x00"

    # Compute exact offsets relative to TIFF header start (after "Exif\x00\x00")
    tiff_hdr_size = 8
    ifd0_count = 6
    ifd0_offset = tiff_hdr_size
    ifd0_size = 2 + ifd0_count * 12 + 4

    exif_ifd_offset = ifd0_offset + ifd0_size
    exif_ifd_count = 1  # ExifVersion = b"0232"
    exif_ifd_size = 2 + exif_ifd_count * 12 + 4

    gps_ifd_offset = exif_ifd_offset + exif_ifd_size
    gps_ifd_count = 5  # VersionID, LatRef, Lat, LonRef, Lon
    gps_ifd_size = 2 + gps_ifd_count * 12 + 4

    data_offset = gps_ifd_offset + gps_ifd_size
    extra = bytearray()

    def alloc(payload: bytes) -> int:
        off = data_offset + len(extra)
        extra.extend(payload)
        return off

    make_off = alloc(make)
    model_off = alloc(model)
    software_off = alloc(software)
    # 55.7558 N = 55 deg 45 min 20.88 sec
    lat_rationals = struct.pack("<IIIIII", 55, 1, 45, 1, 2088, 100)
    lat_off = alloc(lat_rationals)
    # 37.6173 E = 37 deg 37 min 2.28 sec
    lon_rationals = struct.pack("<IIIIII", 37, 1, 37, 1, 228, 100)
    lon_off = alloc(lon_rationals)

    def entry_bytes(tag: int, typ: int, count: int, val_or_off: bytes) -> bytes:
        assert len(val_or_off) == 4
        return struct.pack("<HHI", tag, typ, count) + val_or_off

    ifd0 = bytearray(struct.pack("<H", ifd0_count))
    ifd0.extend(entry_bytes(0x010F, 2, len(make), struct.pack("<I", make_off)))  # Make
    ifd0.extend(entry_bytes(0x0110, 2, len(model), struct.pack("<I", model_off)))  # Model
    ifd0.extend(entry_bytes(0x0112, 3, 1, struct.pack("<HH", 1, 0)))  # Orientation = 1
    ifd0.extend(entry_bytes(0x0131, 2, len(software), struct.pack("<I", software_off)))  # Software
    ifd0.extend(entry_bytes(0x8769, 4, 1, struct.pack("<I", exif_ifd_offset)))  # ExifIFD
    ifd0.extend(entry_bytes(0x8825, 4, 1, struct.pack("<I", gps_ifd_offset)))  # GPSInfoIFD
    ifd0.extend(struct.pack("<I", 0))  # next IFD = 0

    exif_ifd = bytearray(struct.pack("<H", exif_ifd_count))
    exif_ifd.extend(entry_bytes(0x9000, 7, 4, b"0232"))  # ExifVersion 2.32
    exif_ifd.extend(struct.pack("<I", 0))

    gps_ifd = bytearray(struct.pack("<H", gps_ifd_count))
    gps_ifd.extend(entry_bytes(0x0000, 1, 4, bytes([2, 3, 0, 0])))  # GPSVersionID
    gps_ifd.extend(entry_bytes(0x0001, 2, 2, b"N\x00\x00\x00"))  # GPSLatitudeRef
    gps_ifd.extend(entry_bytes(0x0002, 5, 3, struct.pack("<I", lat_off)))  # GPSLatitude
    gps_ifd.extend(entry_bytes(0x0003, 2, 2, b"E\x00\x00\x00"))  # GPSLongitudeRef
    gps_ifd.extend(entry_bytes(0x0004, 5, 3, struct.pack("<I", lon_off)))  # GPSLongitude
    gps_ifd.extend(struct.pack("<I", 0))

    tiff_header = b"II" + struct.pack("<HI", 42, ifd0_offset)
    exif_payload = b"Exif\x00\x00" + tiff_header + bytes(ifd0) + bytes(exif_ifd) + bytes(gps_ifd) + bytes(extra)
    return struct.pack(">BBH", 0xFF, 0xE1, len(exif_payload) + 2) + exif_payload


def _inject_exif_app1(jpeg_bytes: bytes, app1_segment: bytes) -> bytes:
    if jpeg_bytes[:2] != b"\xFF\xD8":
        raise ValueError("Invalid JPEG SOI marker")
    # Insert APP1 directly after SOI (strip any pre-existing APP1 Exif segments)
    pos = 2
    kept = bytearray(b"\xFF\xD8")
    kept.extend(app1_segment)
    while pos + 4 <= len(jpeg_bytes) and jpeg_bytes[pos] == 0xFF:
        marker = jpeg_bytes[pos + 1]
        if marker in (0xDA, 0xD9):
            break
        seg_len = struct.unpack(">H", jpeg_bytes[pos + 2 : pos + 4])[0]
        seg_end = pos + 2 + seg_len
        if marker == 0xE1 and jpeg_bytes[pos + 4 : pos + 10] == b"Exif\x00\x00":
            pos = seg_end
            continue
        kept.extend(jpeg_bytes[pos:seg_end])
        pos = seg_end
    kept.extend(jpeg_bytes[pos:])
    return bytes(kept)


def generate_jpeg(out_path: Path, force_stdlib: bool = False) -> str:
    if _HAS_PIL and not force_stdlib:
        base = _jpeg_pil_graphic()
        mode = "PIL+stdlib-exif"
    else:
        base = _jpeg_stdlib_baseline()
        mode = "pure-stdlib-dct+exif"
    final = _inject_exif_app1(base, _build_exif_app1())
    out_path.write_bytes(final)
    return mode


# ---------------------------------------------------------------------------
# 7. mms-slide-demo.smil (HiddenTrackers)
# ---------------------------------------------------------------------------


def generate_smil(out_path: Path) -> None:
    smil = f"""<?xml version="1.0" encoding="UTF-8"?>
<smil xmlns="http://www.w3.org/2001/SMIL20/Language">
  <head>
    <meta name="title" content="ООО «Ромашка» — MMS-слайд 2026"/>
    <meta name="description" content="Демо-презентация MMS: внутреннее фото cid: и внешний баннер на .invalid"/>
    <layout>
      <root-layout width="640" height="480" backgroundColor="#F7F8F9"/>
      <region id="Image" left="0" top="0" width="640" height="400" fit="meet"/>
      <region id="Banner" left="0" top="400" width="640" height="80" fit="meet"/>
    </layout>
  </head>
  <body>
    <par dur="8s">
      <img src="cid:photo1.jpg" region="Image" alt="Фотография отчёта ООО «Ромашка»"/>
      <img src="{_TRACKER_BANNER_URL}" region="Banner" alt="Внешний баннер (QA-проверка трекера)"/>
    </par>
  </body>
</smil>
"""
    out_path.write_text(smil, encoding="utf-8", newline="\n")


# ---------------------------------------------------------------------------
# CLI entrypoint
# ---------------------------------------------------------------------------


def generate_all(out_dir: Path) -> List[Tuple[str, int, str, str]]:
    out_dir.mkdir(parents=True, exist_ok=True)
    specs = [
        ("romashka-finance-2026.pptx", "Clean", "4-slide 16:9 presentation"),
        ("romashka-finance-2026.xlsx", "Clean", "3-sheet workbook with SUM formulas"),
        ("romashka-finance-2026.docx", "Clean", "Styled financial report"),
        ("romashka-finance-2026-macro-demo.docm", "ActiveContentNeutralized", "Inert VBA stub + .invalid pixel + vanish note"),
        ("romashka-xray-pdf-demo.pdf", "ActiveContentNeutralized", "2-page PDF + inert /J#61vaScript, /FontMatrix, .invalid /URI"),
        ("mms-photo-exif-demo.jpg", "Clean (Exif metadata demo)", "GPS Moscow 55.7558 N, 37.6173 E"),
        ("mms-slide-demo.smil", "HiddenTrackers", "cid:photo1.jpg + .invalid external banner"),
    ]

    generate_pptx(out_dir / specs[0][0])
    generate_xlsx(out_dir / specs[1][0])
    _generate_word(out_dir / specs[2][0], macro_demo=False)
    _generate_word(out_dir / specs[3][0], macro_demo=True)
    generate_pdf(out_dir / specs[4][0])
    jpeg_mode = generate_jpeg(out_dir / specs[5][0])
    generate_smil(out_dir / specs[6][0])

    results: List[Tuple[str, int, str, str]] = []
    for name, verdict, note in specs:
        size = (out_dir / name).stat().st_size
        detail = f"{note} ({jpeg_mode})" if name.endswith(".jpg") else note
        results.append((name, size, verdict, detail))
    return results


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate benign, inert OOO Romashka 2026 & MMS QA demo documents."
    )
    parser.add_argument(
        "--out",
        required=True,
        type=Path,
        help="Target output directory (created if missing; never writes into the repo by default).",
    )
    args = parser.parse_args(argv)
    results = generate_all(args.out.resolve())
    print(f"Generated {len(results)} benign QA demo files in {args.out.resolve()}:")
    for name, size, verdict, detail in results:
        print(f"  - {name:<40} {size:>8} bytes  expected={verdict:<24}  [{detail}]")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
