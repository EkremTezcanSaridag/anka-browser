use anka_css::parse_css;
use anka_html::parse_html;
use anka_layout::compute_layout;

fn layout_fixture(html: &str, viewport_w: u32) -> Vec<anka_layout::LayoutBox> {
    let dom = parse_html(html);
    let mut style_src = String::new();
    collect_style_text(&dom, &mut style_src);
    let rules = parse_css(&style_src);
    compute_layout(&dom, &rules, viewport_w)
}

fn collect_style_text(node: &anka_html::DomNode, out: &mut String) {
    if let anka_html::NodeType::Element(tag) = &node.node_type
        && tag == "style"
    {
        for ch in &node.children {
            if let anka_html::NodeType::Text(t) = &ch.node_type {
                out.push_str(t);
                out.push('\n');
            }
        }
        return;
    }
    for ch in &node.children {
        collect_style_text(ch, out);
    }
}

#[test]
fn benchmark_example_domain_centering_box_sizing_ve_ozgulluk() {
    let html = include_str!("../../../fixtures/example_domain.html");
    let boxes = layout_fixture(html, 960);

    // 1. `div.card { width: 600px; margin: 40px auto; box-sizing: border-box; padding: 32px; }`:
    //    `width` padding dahil tam 600px kalmalı ve 960px ekranda yatayda ortalanmalı (~(960-600)/2 = 180)!
    let card = boxes
        .iter()
        .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#fdfdff"))
        .expect("Example card kutusu bulunmali");
    assert_eq!(card.width, 600);
    assert!(card.x >= 160 && card.x <= 200, "card.x ortalanmali: {}", card.x);

    // 2. CSS Specificity: `div.card p.summary` (0,2,2), sonra gelen `p` (0,0,1) tarafindan ezilmemeli!
    let summary = boxes
        .iter()
        .find(|b| b.text.contains("illustrative examples"))
        .expect("summary metni bulunmali");
    assert_eq!(summary.color, "#1e293b");
}

#[test]
fn benchmark_hacker_news_uzun_inline_akisi_ve_specificity() {
    let html = include_str!("../../../fixtures/hacker_news.html");
    let boxes = layout_fixture(html, 960);

    // 1. `#hnmain .topbar a` (1,1,1) -> sonra gelen `a` (0,0,1) tarafindan ezilmemeli (#000000 kalmalı)
    let hn_title = boxes.iter().find(|b| b.text == "Hacker News").unwrap();
    assert_eq!(hn_title.color, "#000000");

    // 2. `1.` ve uzun 60+ karakter `.storylink` yan yana aynı başlangıç satırında başlamalı (>28 char kesintisine takılmamalı!)
    let rank1 = boxes.iter().find(|b| b.text == "1.").unwrap();
    let story1_first = boxes
        .iter()
        .find(|b| b.tag == "a" && b.text.contains("Building a Zero-Dependency"))
        .expect("Uzun HN linki olmali");
    assert_eq!(rank1.y, story1_first.y);
    assert!(story1_first.x > rank1.x);
}

#[test]
fn benchmark_wikipedia_karma_inline_akis_ve_inline_block_rozet() {
    let html = include_str!("../../../fixtures/wikipedia_article.html");
    let boxes = layout_fixture(html, 980);

    // 1. `.badge { display: inline-block; }` yan yana aynı Y satırında dizilmeli:
    let b1 = boxes.iter().find(|b| b.text == "Acik Kaynak").unwrap();
    let b2 = boxes.iter().find(|b| b.text == "Saf Rust").unwrap();
    assert_eq!(b1.y, b2.y);
    assert!(b2.x > b1.x);

    // 2. `.mw-content p.lead` sonra gelen `p` tarafından ezilmemeli (`#0f172a` korunmalı):
    let telek = boxes.iter().find(|b| b.text == "Telek Engine").unwrap();
    assert_eq!(telek.color, "#0f172a");

    // 3. `Telek Engine` ve ardından gelen `, sifirdan gelistirilen` aynı satırda akmalı:
    let comma_part = boxes
        .iter()
        .find(|b| b.text.contains("sifirdan gelistirilen"))
        .unwrap();
    assert_eq!(telek.y, comma_part.y);

    // 4. `border-left: 4px solid #2563eb` callout kutusu border rengini almalı:
    let callout = boxes
        .iter()
        .find(|b| b.tag == "div" && b.bg_color.as_deref() == Some("#eff6ff"))
        .expect("Bilgi callout kutusu");
    assert_eq!(callout.border_color.as_deref(), Some("#2563eb"));
}

#[test]
fn benchmark_modern_cards_specificity_ve_shorthand_padding() {
    let html = include_str!("../../../fixtures/modern_cards.html");
    let boxes = layout_fixture(html, 920);

    let sub = boxes
        .iter()
        .find(|b| b.text.contains("Specificity kontrolu"))
        .unwrap();
    assert_eq!(sub.color, "#cbd5e1");

    let pills: Vec<_> = boxes.iter().filter(|b| b.tag == "a").collect();
    assert_eq!(pills.len(), 3);
    assert_eq!(pills[0].y, pills[1].y);
    assert!(pills[0].hover_bg_color.as_deref() == Some("#1d4ed8"));
}
