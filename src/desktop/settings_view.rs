//! 2-column Settings modal with 7 categories:
//! General, Appearance, Editor, Media, Shortcuts, Export, Updates.

use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::theme::{Palette, RADIUS_LG, RADIUS_MD, RADIUS_XL, THEME_FAMILIES};
use crate::desktop::ui::{
    BoolCb, ButtonScale, ButtonTone, FeedbackTone, StringCb, UiButton, UiCb, UiInlineNotice, UiKbd,
    UiSegmented, UiStepper, UiSwitch, UiTextField, ui_icon,
};
use crate::desktop::updater::UpdateState;
use crate::export::typst::runner::TypstAvailability;
use crate::export::typst::templates::TemplateConfig;
use crate::i18n::{UiLanguage, tr, tr_name};
use crate::preferences::{
    AppearanceMode, CUSTOMIZABLE_SHORTCUTS, ColumnTier, ImageDestination, LineEndingPref,
    Preferences, StorageProvider, TocPosition, format_shortcut_display,
};
use crate::updater::{CURRENT_VERSION, GITHUB_REPO, InstallKind, RELEASES_PAGE_URL};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants};
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Div, ElementId, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, ScrollHandle, SharedString, Size, StatefulInteractiveElement,
    StyleRefinement, Styled, Window, div, px, rgb, transparent_black,
};
use std::rc::Rc;

pub(crate) type SettingsTabCb = Rc<dyn Fn(SettingsTab, &mut Window, &mut App)>;
pub(crate) type PrefsMutCb = Rc<dyn Fn(Box<dyn FnOnce(&mut Preferences)>, &mut Window, &mut App)>;
pub(crate) type RecordShortcutCb = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;
pub(crate) type FontPickerToggleCb = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
pub(crate) type SettingsDirCb = Rc<dyn Fn(SettingsDirTarget, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsDirTarget {
    AppData,
    Themes,
    Templates,
}

#[derive(Clone, Debug)]
pub(crate) struct FontSettingsMeta {
    pub default_ui: String,
    pub default_prose: String,
    pub default_code: String,
    pub effective_ui: String,
    pub effective_prose: String,
    pub effective_code: String,
    pub ui_missing: bool,
    pub prose_missing: bool,
    pub code_missing: bool,
    pub ui_choices: Vec<String>,
    pub prose_choices: Vec<String>,
    pub code_choices: Vec<String>,
    pub all_fonts: &'static [String],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Appearance,
    Editor,
    Media,
    Shortcuts,
    Export,
    Updates,
}

pub(crate) struct SettingsDialogProps<'a> {
    pub active_tab: SettingsTab,
    pub prefs: &'a Preferences,
    pub palette: Palette,
    pub viewport_size: Size<Pixels>,
    pub custom_themes: &'a [(String, String, Palette)],
    pub templates: &'a [TemplateConfig],
    pub typst_status: &'a TypstAvailability,
    pub export_running: bool,
    pub recording_shortcut_id: Option<&'a str>,
    pub shortcut_notice: Option<&'a (FeedbackTone, String)>,
    pub font_meta: &'a FontSettingsMeta,
    pub open_font_picker: Option<usize>,
    pub font_search_input: &'a Entity<InputState>,
    pub font_search_query: &'a str,
    pub font_picker_scroll: &'a ScrollHandle,
    pub assets_input: &'a Entity<InputState>,
    pub scroll_handle: &'a ScrollHandle,
    pub update_state: &'a UpdateState,
    pub install_kind: InstallKind,
}

pub(crate) struct SettingsDialogCallbacks {
    pub on_switch_tab: SettingsTabCb,
    pub on_update_prefs: PrefsMutCb,
    pub on_toggle_font_picker: FontPickerToggleCb,
    pub on_record_shortcut: RecordShortcutCb,
    pub on_reset_shortcut: StringCb,
    pub on_reset_shortcuts: UiCb,
    pub on_reset_defaults: UiCb,
    pub on_assoc_action: BoolCb,
    pub on_open_dir: SettingsDirCb,
    pub on_configure_s3: UiCb,
    pub on_template_library: UiCb,
    pub on_browse_typst: UiCb,
    pub on_redetect_typst: UiCb,
    pub on_clear_typst_path: UiCb,
    pub on_check_updates: UiCb,
    pub on_open_update_dialog: UiCb,
    pub on_close: UiCb,
}

pub(crate) fn storage_provider_label(provider: StorageProvider, lang: UiLanguage) -> String {
    tr(
        lang,
        match provider {
            StorageProvider::S3 => "settings.provider_s3",
            StorageProvider::TencentCos => "settings.provider_cos",
            StorageProvider::AliyunOss => "settings.provider_oss",
        },
    )
}

pub(crate) fn render_settings_dialog(
    props: SettingsDialogProps<'_>,
    callbacks: SettingsDialogCallbacks,
) -> impl IntoElement {
    let SettingsDialogProps {
        active_tab,
        prefs,
        palette,
        viewport_size,
        custom_themes,
        templates,
        typst_status,
        export_running,
        recording_shortcut_id,
        shortcut_notice,
        font_meta,
        open_font_picker,
        font_search_input,
        font_search_query,
        font_picker_scroll,
        assets_input,
        scroll_handle,
        update_state,
        install_kind,
    } = props;

    let SettingsDialogCallbacks {
        on_switch_tab,
        on_update_prefs,
        on_toggle_font_picker,
        on_record_shortcut,
        on_reset_shortcut,
        on_reset_shortcuts,
        on_reset_defaults,
        on_assoc_action,
        on_open_dir,
        on_configure_s3,
        on_template_library,
        on_browse_typst,
        on_redetect_typst,
        on_clear_typst_path,
        on_check_updates,
        on_open_update_dialog,
        on_close,
    } = callbacks;

    let lang = prefs.language;
    let english = lang.is_english();
    let base = palette;
    let fp = base.floating();

    let compact = viewport_size.width < px(840.) || viewport_size.height < px(624.);
    let inset = if compact { px(16.) } else { px(24.) };
    let modal_w = (viewport_size.width - if compact { px(32.) } else { px(56.) })
        .min(px(780.0))
        .max(px(620.0));
    let modal_h = (viewport_size.height - if compact { px(32.) } else { px(64.) })
        .min(px(560.0))
        .max(px(420.0));

    let tabs: [(SettingsTab, &'static str, String, String); 7] = [
        (
            SettingsTab::General,
            "settings",
            tr(lang, "settings.tab_general"),
            tr(lang, "settings.tab_general_sub"),
        ),
        (
            SettingsTab::Appearance,
            "appearance",
            tr(lang, "settings.tab_appearance"),
            tr(lang, "settings.tab_appearance_sub"),
        ),
        (
            SettingsTab::Editor,
            "edit",
            tr(lang, "settings.tab_editor"),
            tr(lang, "settings.tab_editor_sub"),
        ),
        (
            SettingsTab::Media,
            "image",
            tr(lang, "settings.tab_media"),
            tr(lang, "settings.tab_media_sub"),
        ),
        (
            SettingsTab::Shortcuts,
            "code",
            tr(lang, "settings.tab_shortcuts"),
            tr(lang, "settings.tab_shortcuts_sub"),
        ),
        (
            SettingsTab::Export,
            "export",
            tr(lang, "settings.tab_export"),
            tr(lang, "settings.tab_export_sub"),
        ),
        (
            SettingsTab::Updates,
            "refresh",
            tr(lang, "settings.tab_updates"),
            tr(lang, "settings.tab_updates_sub"),
        ),
    ];

    let has_update_badge = matches!(
        update_state,
        UpdateState::Available(_) | UpdateState::ReadyToInstall(_)
    );

    let (_, _, tab_title, tab_subtitle) = tabs
        .iter()
        .find(|(t, _, _, _)| *t == active_tab)
        .cloned()
        .unwrap_or_else(|| tabs[0].clone());

    // ── Left Navigation Rail ────────────────────────────────────────────────
    let mut nav = div()
        .w(px(184.0))
        .h_full()
        .flex_shrink_0()
        .bg(rgb(base.rail()))
        .rounded_tl(px(RADIUS_XL - 1.0))
        .rounded_bl(px(RADIUS_XL - 1.0))
        .border_r_1()
        .border_color(Palette::hsla_alpha(fp.border, 0.55))
        .px(px(10.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .px(px(8.0))
                .pb(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(15.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(base.ink))
                        .child(tr(lang, "settings.title")),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(base.quiet_text()))
                        .child(if cfg!(target_os = "macos") {
                            "⌘,"
                        } else {
                            "Ctrl+,"
                        }),
                ),
        );

    for (idx, (tab_kind, ic, label, _)) in tabs.into_iter().enumerate() {
        let selected = tab_kind == active_tab;
        let row_bg: Hsla = if selected {
            rgb(base.nav_selected_bg(true)).into()
        } else {
            transparent_black()
        };
        let sw = on_switch_tab.clone();
        nav = nav.child(
            Button::new(("settings-tab", idx))
                .ghost()
                .h(px(36.0))
                .w_full()
                .px(px(10.0))
                .rounded(px(RADIUS_MD))
                .bg(row_bg)
                .text_color(rgb(if selected { base.ink } else { base.muted }))
                .cursor_pointer()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .text_size(px(14.0))
                        .font_weight(FontWeight::NORMAL)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(if selected { base.accent } else { base.muted }))
                                .child(icon(ic).with_size(px(15.5))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(if selected { base.ink } else { base.muted }))
                                .child(label),
                        )
                        .when(tab_kind == SettingsTab::Updates && has_update_badge, |d| {
                            d.child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(base.accent)),
                            )
                        }),
                )
                .on_click(move |_, w, cx| sw(tab_kind, w, cx)),
        );
    }

    nav = nav.child(div().flex_1()).child(
        UiButton::new(
            "settings-reset-nav",
            tr(lang, "settings.reset_defaults"),
            base,
        )
        .tone(ButtonTone::Ghost)
        .scale(ButtonScale::Md)
        .editor_icon("refresh")
        .full_width()
        .tooltip(tr(lang, "settings.reset_defaults_tooltip"))
        .on_click(move |_, w, cx| on_reset_defaults(w, cx)),
    );

    // ── Right Scrollable Content ────────────────────────────────────────────
    let mut body = div()
        .id("settings-scroll-body")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .px(inset)
        .pt(px(8.0))
        .pb(px(24.0))
        .flex()
        .flex_col();

    let setting_group =
        |id: &'static str, title: Option<SharedString>| setting_group_box(id, title, fp);

    match active_tab {
        SettingsTab::General => {
            let u_zh = on_update_prefs.clone();
            let u_en = on_update_prefs.clone();
            let u_ro = on_update_prefs.clone();
            let u_autosave = on_update_prefs.clone();
            let u_eol1 = on_update_prefs.clone();
            let u_eol2 = on_update_prefs.clone();
            let u_eol3 = on_update_prefs.clone();
            let assoc_reg = on_assoc_action.clone();
            let assoc_unreg = on_assoc_action;
            let open_app_dir = on_open_dir.clone();

            body = body
                .child(
                    setting_group("set-grp-general-lang", None).child(
                        setting_row(
                            tr(lang, "settings.language"),
                            tr(lang, "settings.language_desc"),
                            fp,
                            UiSegmented::new("set-lang", fp)
                                .item(
                                    "简体中文",
                                    prefs.language == UiLanguage::ZhCn,
                                    move |w, cx| {
                                        u_zh(Box::new(|p| p.language = UiLanguage::ZhCn), w, cx);
                                    },
                                )
                                .item("English", prefs.language == UiLanguage::En, move |w, cx| {
                                    u_en(Box::new(|p| p.language = UiLanguage::En), w, cx);
                                }),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-files-saving",
                        Some(tr(lang, "settings.sec_files_saving").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.auto_save"),
                        tr(lang, "settings.auto_save_desc"),
                        fp,
                        UiSwitch::new("set-auto-save", prefs.auto_save).on_toggle(
                            move |v, w, cx| {
                                u_autosave(Box::new(move |p| p.auto_save = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.external_readonly"),
                        tr(lang, "settings.external_readonly_desc"),
                        fp,
                        UiSwitch::new("set-ext-ro", prefs.external_open_readonly).on_toggle(
                            move |v, w, cx| {
                                u_ro(Box::new(move |p| p.external_open_readonly = v), w, cx);
                            },
                        ),
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.line_ending"),
                            tr(lang, "settings.line_ending_desc"),
                            fp,
                            UiSegmented::new("set-eol", fp)
                                .item(
                                    tr(lang, "settings.line_ending_preserve"),
                                    prefs.line_ending == LineEndingPref::Preserve,
                                    move |w, cx| {
                                        u_eol1(
                                            Box::new(|p| p.line_ending = LineEndingPref::Preserve),
                                            w,
                                            cx,
                                        );
                                    },
                                )
                                .item(
                                    "LF",
                                    prefs.line_ending == LineEndingPref::Lf,
                                    move |w, cx| {
                                        u_eol2(
                                            Box::new(|p| p.line_ending = LineEndingPref::Lf),
                                            w,
                                            cx,
                                        );
                                    },
                                )
                                .item(
                                    "CRLF",
                                    prefs.line_ending == LineEndingPref::Crlf,
                                    move |w, cx| {
                                        u_eol3(
                                            Box::new(|p| p.line_ending = LineEndingPref::Crlf),
                                            w,
                                            cx,
                                        );
                                    },
                                ),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-system-data",
                        Some(tr(lang, "settings.sec_system_data").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.file_assoc_title"),
                        tr(lang, "settings.file_assoc_desc"),
                        fp,
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                UiButton::new(
                                    "assoc-reg",
                                    tr(lang, "settings.register_assoc_short"),
                                    fp,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Secondary)
                                .on_click(move |_, w, cx| assoc_reg(true, w, cx)),
                            )
                            .child(
                                UiButton::new(
                                    "assoc-unreg",
                                    tr(lang, "settings.unregister_assoc"),
                                    fp,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .on_click(move |_, w, cx| assoc_unreg(false, w, cx)),
                            ),
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.open_config_dir"),
                            tr(lang, "settings.open_config_dir_desc"),
                            fp,
                            UiButton::new(
                                "settings-open-config-dir",
                                tr(lang, "settings.open_dir_btn"),
                                fp,
                            )
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .editor_icon("folder")
                            .on_click(move |_, w, cx| {
                                open_app_dir(SettingsDirTarget::AppData, w, cx)
                            }),
                        )
                        .border_b_0(),
                    ),
                );
        }
        SettingsTab::Appearance => {
            let a_light = on_update_prefs.clone();
            let a_dark = on_update_prefs.clone();
            let a_sys = on_update_prefs.clone();
            let s_compact = on_update_prefs.clone();
            let s_default = on_update_prefs.clone();
            let s_comf = on_update_prefs.clone();
            let open_themes_dir = on_open_dir.clone();

            let gallery_title = if base.dark {
                tr(lang, "settings.palette_dark")
            } else {
                tr(lang, "settings.palette_light")
            };

            let swatch_grid =
                theme_swatch_grid(prefs, base.dark, english, custom_themes, &on_update_prefs);

            body = body
                .child(setting_row(
                    tr(lang, "settings.appearance_mode"),
                    tr(lang, "settings.appearance_mode_desc"),
                    fp,
                    UiSegmented::new("set-app-mode", fp)
                        .item(
                            tr(lang, "settings.mode_light"),
                            prefs.appearance == AppearanceMode::Light,
                            move |w, cx| {
                                a_light(Box::new(|p| p.appearance = AppearanceMode::Light), w, cx);
                            },
                        )
                        .item(
                            tr(lang, "settings.mode_dark"),
                            prefs.appearance == AppearanceMode::Dark,
                            move |w, cx| {
                                a_dark(Box::new(|p| p.appearance = AppearanceMode::Dark), w, cx);
                            },
                        )
                        .item(
                            tr(lang, "settings.mode_system"),
                            prefs.appearance == AppearanceMode::System,
                            move |w, cx| {
                                a_sys(Box::new(|p| p.appearance = AppearanceMode::System), w, cx);
                            },
                        ),
                ))
                .child(
                    setting_group("set-grp-palette", Some(gallery_title.into()))
                        .child(div().py(px(10.0)).child(swatch_grid))
                        .child(
                            setting_row(
                                tr(lang, "settings.custom_themes"),
                                tr(lang, "settings.custom_themes_desc"),
                                fp,
                                UiButton::new(
                                    "settings-open-themes-dir",
                                    tr(lang, "settings.open_themes_dir"),
                                    fp,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Secondary)
                                .editor_icon("folder")
                                .on_click(move |_, w, cx| {
                                    open_themes_dir(SettingsDirTarget::Themes, w, cx);
                                }),
                            )
                            .border_b_0(),
                        ),
                )
                .child(
                    setting_group(
                        "set-grp-interface",
                        Some(tr(lang, "settings.sec_interface").into()),
                    )
                    .child(font_picker_row(FontPickerRowProps {
                        section_idx: 0,
                        label: tr(lang, "settings.ui_font"),
                        subtitle: tr(lang, "settings.ui_font_desc"),
                        specimen: "Aa 永",
                        current_pref: &prefs.ui_font,
                        default_label: &font_meta.default_ui,
                        effective: &font_meta.effective_ui,
                        missing: font_meta.ui_missing,
                        choices: &font_meta.ui_choices,
                        all_fonts: font_meta.all_fonts,
                        is_open: open_font_picker == Some(0),
                        has_bottom_divider: true,
                        search_input: font_search_input,
                        search_query: font_search_query,
                        picker_scroll: font_picker_scroll,
                        english,
                        palette: fp,
                        on_toggle: on_toggle_font_picker.clone(),
                        on_select: Rc::new({
                            let upd = on_update_prefs.clone();
                            move |val, w, cx| upd(Box::new(move |p| p.ui_font = val), w, cx)
                        }),
                    }))
                    .child(
                        setting_row(
                            tr(lang, "settings.ui_scale"),
                            tr(lang, "settings.ui_scale_desc"),
                            fp,
                            UiSegmented::new("set-ui-scale", fp)
                                .item(
                                    tr(lang, "settings.scale_compact"),
                                    prefs.ui_scale == 12,
                                    move |w, cx| {
                                        s_compact(Box::new(|p| p.ui_scale = 12), w, cx);
                                    },
                                )
                                .item(
                                    tr(lang, "settings.scale_default"),
                                    prefs.ui_scale == 13,
                                    move |w, cx| {
                                        s_default(Box::new(|p| p.ui_scale = 13), w, cx);
                                    },
                                )
                                .item(
                                    tr(lang, "settings.scale_comfortable"),
                                    prefs.ui_scale == 14,
                                    move |w, cx| {
                                        s_comf(Box::new(|p| p.ui_scale = 14), w, cx);
                                    },
                                ),
                        )
                        .border_b_0(),
                    ),
                );
        }
        SettingsTab::Editor => {
            let cur_prose_sz = prefs.font_size;
            let cur_code_sz = prefs.code_size;
            let preview_lh = f32::from(prefs.line_height_x100) / 100.0;
            let preview_prose_sz = prefs.font_size.clamp(14.0, 20.0);
            let preview_code_sz = f32::from(prefs.code_size).clamp(12.0, 16.0);

            let mut preview_content = StyleRefinement::default();
            preview_content.padding.left = Some(px(14.0).into());
            preview_content.padding.right = Some(px(14.0).into());
            preview_content.padding.top = Some(px(12.0).into());
            preview_content.padding.bottom = Some(px(12.0).into());
            preview_content.gap.height = Some(px(7.0).into());

            let preview_box = GroupBox::new()
                .id("set-font-preview")
                .fill()
                .my(px(10.0))
                .content_style(preview_content)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(12.5))
                        .text_color(rgb(fp.quiet_text()))
                        .child(tr(lang, "settings.preview_label"))
                        .child(format!(
                            "{} · {:.0}px / {:.2}",
                            font_meta.effective_prose, prefs.font_size, preview_lh
                        )),
                )
                .child(
                    div()
                        .font_family(font_meta.effective_prose.clone())
                        .text_size(px(preview_prose_sz))
                        .line_height(px(preview_prose_sz * preview_lh))
                        .text_color(rgb(fp.ink))
                        .child(tr(lang, "settings.preview_sample")),
                )
                .child(
                    div()
                        .font_family(font_meta.effective_code.clone())
                        .text_size(px(preview_code_sz))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgb(fp.paper))
                        .border_1()
                        .border_color(Palette::hsla_alpha(fp.edge(), 0.55))
                        .text_color(rgb(fp.muted))
                        .child(
                            "fn marktype(doc: &Markdown) -> Result<Pdf> { typst::compile(doc) }",
                        ),
                );

            let f_dec = on_update_prefs.clone();
            let f_inc = on_update_prefs.clone();
            let lh1 = on_update_prefs.clone();
            let lh2 = on_update_prefs.clone();
            let lh3 = on_update_prefs.clone();
            let c_dec = on_update_prefs.clone();
            let c_inc = on_update_prefs.clone();
            let u_cw = on_update_prefs.clone();
            let u_hs = on_update_prefs.clone();
            let tbl_auto = on_update_prefs.clone();
            let tbl_eq = on_update_prefs.clone();

            let mut col_seg = UiSegmented::new("set-col-tier", fp);
            for tier in [
                ColumnTier::Narrow,
                ColumnTier::Standard,
                ColumnTier::Wide,
                ColumnTier::Full,
            ] {
                let upd = on_update_prefs.clone();
                col_seg =
                    col_seg.item(tier.label(lang), prefs.column_tier == tier, move |w, cx| {
                        upd(Box::new(move |p| p.column_tier = tier), w, cx);
                    });
            }

            let u_mt = on_update_prefs.clone();
            let u_toc_auto = on_update_prefs.clone();
            let u_toc_left = on_update_prefs.clone();
            let u_toc_right = on_update_prefs.clone();
            let toc_pos_seg = UiSegmented::new("set-toc-pos", fp)
                .item(
                    tr(lang, "settings.toc_position_left"),
                    prefs.toc_position == TocPosition::Left,
                    move |w, cx| {
                        u_toc_left(Box::new(|p| p.toc_position = TocPosition::Left), w, cx);
                    },
                )
                .item(
                    tr(lang, "settings.toc_position_right"),
                    prefs.toc_position == TocPosition::Right,
                    move |w, cx| {
                        u_toc_right(Box::new(|p| p.toc_position = TocPosition::Right), w, cx);
                    },
                );
            let u_pf = on_update_prefs.clone();
            let u_tw = on_update_prefs.clone();
            let u_ap = on_update_prefs.clone();
            let t2 = on_update_prefs.clone();
            let t4 = on_update_prefs.clone();

            body = body
                .child(
                    setting_group(
                        "set-grp-editor-tabs",
                        Some(tr(lang, "settings.sec_editor_tabs").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.multi_tab"),
                        tr(lang, "settings.multi_tab_desc"),
                        fp,
                        UiSwitch::new("set-multi-tab", prefs.multi_tab).on_toggle(
                            move |v, w, cx| {
                                u_mt(Box::new(move |p| p.multi_tab = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.toc_auto_open"),
                        tr(lang, "settings.toc_auto_open_desc"),
                        fp,
                        UiSwitch::new("set-toc-auto-open", prefs.toc_auto_open).on_toggle(
                            move |v, w, cx| {
                                u_toc_auto(Box::new(move |p| p.toc_auto_open = v), w, cx);
                            },
                        ),
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.toc_position"),
                            tr(lang, "settings.toc_position_desc"),
                            fp,
                            toc_pos_seg,
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-doc-fonts",
                        Some(tr(lang, "settings.sec_doc_fonts").into()),
                    )
                    .child(font_picker_row(FontPickerRowProps {
                        section_idx: 1,
                        label: tr(lang, "settings.prose_font"),
                        subtitle: tr(lang, "settings.prose_font_desc"),
                        specimen: "Aa 永",
                        current_pref: &prefs.prose_font,
                        default_label: &font_meta.default_prose,
                        effective: &font_meta.effective_prose,
                        missing: font_meta.prose_missing,
                        choices: &font_meta.prose_choices,
                        all_fonts: font_meta.all_fonts,
                        is_open: open_font_picker == Some(1),
                        has_bottom_divider: true,
                        search_input: font_search_input,
                        search_query: font_search_query,
                        picker_scroll: font_picker_scroll,
                        english,
                        palette: fp,
                        on_toggle: on_toggle_font_picker.clone(),
                        on_select: Rc::new({
                            let upd = on_update_prefs.clone();
                            move |val, w, cx| upd(Box::new(move |p| p.prose_font = val), w, cx)
                        }),
                    }))
                    .child(font_picker_row(FontPickerRowProps {
                        section_idx: 2,
                        label: tr(lang, "settings.code_font"),
                        subtitle: tr(lang, "settings.code_font_desc"),
                        specimen: "fn(x)",
                        current_pref: &prefs.code_font,
                        default_label: &font_meta.default_code,
                        effective: &font_meta.effective_code,
                        missing: font_meta.code_missing,
                        choices: &font_meta.code_choices,
                        all_fonts: font_meta.all_fonts,
                        is_open: open_font_picker == Some(2),
                        has_bottom_divider: false,
                        search_input: font_search_input,
                        search_query: font_search_query,
                        picker_scroll: font_picker_scroll,
                        english,
                        palette: fp,
                        on_toggle: on_toggle_font_picker,
                        on_select: Rc::new({
                            let upd = on_update_prefs.clone();
                            move |val, w, cx| upd(Box::new(move |p| p.code_font = val), w, cx)
                        }),
                    })),
                )
                .child(preview_box)
                .child(
                    setting_group(
                        "set-grp-size-rhythm",
                        Some(tr(lang, "settings.sec_size_rhythm").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.font_size"),
                        tr(lang, "settings.font_size_desc"),
                        fp,
                        UiStepper::new(
                            "prose-smaller",
                            "prose-larger",
                            format!("{:.0} px", prefs.font_size),
                            tr(lang, "settings.dec_font_size"),
                            tr(lang, "settings.inc_font_size"),
                            prefs.font_size > 14.0,
                            prefs.font_size < 24.0,
                            fp,
                        )
                        .on_dec(move |_, w, cx| {
                            f_dec(
                                Box::new(move |p| {
                                    p.font_size = (cur_prose_sz - 1.0).clamp(14.0, 24.0)
                                }),
                                w,
                                cx,
                            );
                        })
                        .on_inc(move |_, w, cx| {
                            f_inc(
                                Box::new(move |p| {
                                    p.font_size = (cur_prose_sz + 1.0).clamp(14.0, 24.0)
                                }),
                                w,
                                cx,
                            );
                        }),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.line_height"),
                        tr(lang, "settings.line_height_desc"),
                        fp,
                        UiSegmented::new("set-line-height", fp)
                            .item(
                                tr(lang, "settings.lh_compact"),
                                prefs.line_height_x100 == 150,
                                move |w, cx| {
                                    lh1(Box::new(|p| p.line_height_x100 = 150), w, cx);
                                },
                            )
                            .item(
                                tr(lang, "settings.lh_comfortable"),
                                prefs.line_height_x100 == 168,
                                move |w, cx| {
                                    lh2(Box::new(|p| p.line_height_x100 = 168), w, cx);
                                },
                            )
                            .item(
                                tr(lang, "settings.lh_relaxed"),
                                prefs.line_height_x100 == 185,
                                move |w, cx| {
                                    lh3(Box::new(|p| p.line_height_x100 = 185), w, cx);
                                },
                            ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.code_size"),
                        tr(lang, "settings.code_size_desc"),
                        fp,
                        UiStepper::new(
                            "code-smaller",
                            "code-larger",
                            format!("{} px", prefs.code_size),
                            tr(lang, "settings.dec_code_size"),
                            tr(lang, "settings.inc_code_size"),
                            prefs.code_size > 12,
                            prefs.code_size < 18,
                            fp,
                        )
                        .on_dec(move |_, w, cx| {
                            c_dec(
                                Box::new(move |p| {
                                    p.code_size = cur_code_sz.saturating_sub(1).clamp(12, 18)
                                }),
                                w,
                                cx,
                            );
                        })
                        .on_inc(move |_, w, cx| {
                            c_inc(
                                Box::new(move |p| {
                                    p.code_size = cur_code_sz.saturating_add(1).clamp(12, 18)
                                }),
                                w,
                                cx,
                            );
                        }),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.code_wrap"),
                        tr(lang, "settings.code_wrap_desc"),
                        fp,
                        UiSwitch::new("set-code-wrap", prefs.code_wrap).on_toggle(
                            move |v, w, cx| {
                                u_cw(Box::new(move |p| p.code_wrap = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.hide_syntax_markers"),
                        tr(lang, "settings.hide_syntax_markers_desc"),
                        fp,
                        UiSwitch::new("set-hide-syntax", prefs.hide_syntax_markers).on_toggle(
                            move |v, w, cx| {
                                u_hs(Box::new(move |p| p.hide_syntax_markers = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.column_width"),
                        tr(lang, "settings.column_width_desc"),
                        fp,
                        col_seg,
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.table_col_width"),
                            tr(lang, "settings.table_col_width_desc"),
                            fp,
                            UiSegmented::new("set-table-col", fp)
                                .item(
                                    tr(lang, "settings.table_col_auto"),
                                    prefs.table_auto_width,
                                    move |w, cx| {
                                        tbl_auto(Box::new(|p| p.table_auto_width = true), w, cx);
                                    },
                                )
                                .item(
                                    tr(lang, "settings.table_col_equal"),
                                    !prefs.table_auto_width,
                                    move |w, cx| {
                                        tbl_eq(Box::new(|p| p.table_auto_width = false), w, cx);
                                    },
                                ),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-writing",
                        Some(tr(lang, "settings.sec_writing_aids").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.paragraph_focus"),
                        tr(lang, "settings.paragraph_focus_desc"),
                        fp,
                        UiSwitch::new("set-para-focus", prefs.paragraph_focus).on_toggle(
                            move |v, w, cx| {
                                u_pf(Box::new(move |p| p.paragraph_focus = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.typewriter"),
                        tr(lang, "settings.typewriter_desc"),
                        fp,
                        UiSwitch::new("set-typewriter", prefs.typewriter).on_toggle(
                            move |v, w, cx| {
                                u_tw(Box::new(move |p| p.typewriter = v), w, cx);
                            },
                        ),
                    ))
                    .child(setting_row(
                        tr(lang, "settings.auto_pairs"),
                        tr(lang, "settings.auto_pairs_desc"),
                        fp,
                        UiSwitch::new("set-auto-pairs", prefs.auto_pairs).on_toggle(
                            move |v, w, cx| {
                                u_ap(Box::new(move |p| p.auto_pairs = v), w, cx);
                            },
                        ),
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.tab_size"),
                            tr(lang, "settings.tab_size_desc"),
                            fp,
                            UiSegmented::new("set-tab-size", fp)
                                .item(
                                    tr(lang, "settings.spaces_2"),
                                    prefs.tab_size == 2,
                                    move |w, cx| {
                                        t2(Box::new(|p| p.tab_size = 2), w, cx);
                                    },
                                )
                                .item(
                                    tr(lang, "settings.spaces_4"),
                                    prefs.tab_size == 4,
                                    move |w, cx| {
                                        t4(Box::new(|p| p.tab_size = 4), w, cx);
                                    },
                                ),
                        )
                        .border_b_0(),
                    ),
                );
        }
        SettingsTab::Media => {
            let u_img = on_update_prefs.clone();
            let mut destination = UiSegmented::new("set-image-destination", fp);
            for (mode, key) in [
                (ImageDestination::Local, "settings.image_local"),
                (ImageDestination::Ask, "settings.image_ask"),
                (ImageDestination::Remote, "settings.image_remote"),
            ] {
                let update = on_update_prefs.clone();
                destination = destination.item(
                    tr(lang, key),
                    prefs.image_destination == mode,
                    move |w, cx| {
                        update(Box::new(move |p| p.image_destination = mode), w, cx);
                    },
                );
            }
            let bucket = prefs.s3.bucket.trim();
            let s3_status = if bucket.is_empty() {
                tr(lang, "settings.s3_unconfigured")
            } else {
                format!(
                    "{} · {bucket}",
                    storage_provider_label(prefs.s3.provider, lang)
                )
            };
            let subdir = prefs.assets_subdir.trim();
            let clean_subdir = if subdir.is_empty() { "assets" } else { subdir };
            let clean_subdir = clean_subdir.trim_matches(|c| c == '/' || c == '\\');
            let preview_path = format!("![screenshot](./{clean_subdir}/image-20261212.png)");

            body = body
                .child(
                    setting_group(
                        "set-grp-insert-img",
                        Some(tr(lang, "settings.sec_insert_images").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.image_destination"),
                        tr(lang, "settings.image_destination_desc"),
                        fp,
                        destination,
                    ))
                    .child(
                        setting_row(
                            tr(lang, "settings.s3_storage"),
                            s3_status,
                            fp,
                            UiButton::new(
                                "set-configure-s3",
                                tr(lang, "settings.configure_s3"),
                                fp,
                            )
                            .tone(ButtonTone::Secondary)
                            .on_click(move |_, w, cx| on_configure_s3(w, cx)),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-remote-img",
                        Some(tr(lang, "settings.sec_remote_images").into()),
                    )
                    .child(
                        setting_row(
                            tr(lang, "settings.allow_remote_images"),
                            tr(lang, "settings.allow_remote_images_desc"),
                            fp,
                            UiSwitch::new("set-remote-img", prefs.allow_remote_images).on_toggle(
                                move |v, w, cx| {
                                    u_img(Box::new(move |p| p.allow_remote_images = v), w, cx);
                                },
                            ),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-local-img",
                        Some(tr(lang, "settings.sec_local_images").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.assets_dir"),
                        tr(lang, "settings.assets_dir_desc"),
                        fp,
                        div()
                            .w(px(210.0))
                            .child(UiTextField::new(assets_input).small()),
                    ))
                    .child(
                        div().w_full().py(px(11.0)).child(
                            div()
                                .px(px(13.0))
                                .py(px(10.0))
                                .rounded(px(9.0))
                                .bg(rgb(base.rail()))
                                .border_1()
                                .border_color(Palette::hsla_alpha(fp.edge(), 0.55))
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(fp.quiet_text()))
                                        .child(tr(lang, "settings.img_path_preview")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(font_meta.effective_code.clone())
                                        .text_size(px(13.5))
                                        .text_color(rgb(fp.ink))
                                        .child(preview_path),
                                ),
                        ),
                    ),
                );
        }
        SettingsTab::Shortcuts => {
            let has_overrides = !prefs.shortcuts.is_empty();
            let top_bar = div()
                .w_full()
                .pt(px(6.0))
                .pb(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.5))
                        .text_color(rgb(fp.muted))
                        .child(tr(lang, "settings.shortcut_record_hint")),
                )
                .when(has_overrides, |d| {
                    d.child(
                        UiButton::new("sc-reset-all", tr(lang, "settings.reset_shortcuts"), fp)
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Ghost)
                            .editor_icon("refresh")
                            .on_click(move |_, w, cx| on_reset_shortcuts(w, cx)),
                    )
                });

            body = body.child(top_bar);
            if let Some((tone, msg)) = shortcut_notice {
                body = body.child(div().pb(px(8.0)).child(UiInlineNotice::new(
                    *tone,
                    msg.clone(),
                    fp,
                )));
            }

            let mut sc_group = setting_group("set-grp-shortcuts-list", None);
            let total = CUSTOMIZABLE_SHORTCUTS.len();
            for (idx, spec) in CUSTOMIZABLE_SHORTCUTS.iter().enumerate() {
                let id = spec.id;
                let id_owned = id.to_owned();
                let name = if english {
                    spec.label_en
                } else {
                    spec.label_zh
                };
                let effective = prefs.effective_shortcut(id).unwrap_or(spec.default_win);
                let display = format_shortcut_display(effective);
                let is_custom = prefs.shortcuts.contains_key(id);
                let is_recording = recording_shortcut_id == Some(id);
                let is_duplicate = !is_recording
                    && CUSTOMIZABLE_SHORTCUTS.iter().any(|other| {
                        other.id != id
                            && prefs
                                .effective_shortcut(other.id)
                                .unwrap_or(other.default_win)
                                .eq_ignore_ascii_case(effective)
                    });

                let rec_cb = on_record_shortcut.clone();
                let rec_id = id_owned.clone();
                let keycap_btn: gpui_kit::AnyElement = if is_recording {
                    div()
                        .id(("sc-rec", idx))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(fp.accent_soft_alpha(if fp.dark { 0.28 } else { 0.16 }))
                        .border_1()
                        .border_color(rgb(fp.accent))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(fp.accent))
                        .cursor_pointer()
                        .on_click(move |_, w, cx| rec_cb(None, w, cx))
                        .child(tr(lang, "settings.shortcut_press"))
                        .into_any_element()
                } else {
                    div()
                        .id(("sc-key", idx))
                        .px(px(4.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(Palette::hsla_alpha(
                                fp.ink,
                                if fp.dark { 0.12 } else { 0.06 },
                            ))
                        })
                        .on_click(move |_, w, cx| rec_cb(Some(rec_id.clone()), w, cx))
                        .child(UiKbd::new(display, fp).keycap())
                        .into_any_element()
                };

                let reset_cb = on_reset_shortcut.clone();
                let reset_id = id_owned;
                let mut row = div()
                    .w_full()
                    .py(px(9.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(rgb(fp.ink))
                                    .child(name),
                            )
                            .when(is_custom, |d| {
                                d.child(div().size(px(6.0)).rounded_full().bg(rgb(fp.accent)))
                            })
                            .when(is_duplicate, |d| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::hsla_alpha(
                                            fp.danger,
                                            if fp.dark { 0.20 } else { 0.12 },
                                        ))
                                        .border_1()
                                        .border_color(Palette::hsla_alpha(fp.danger, 0.40))
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(fp.danger))
                                        .child(tr(lang, "settings.shortcut_conflict_badge")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_custom && !is_recording, |d| {
                                d.child(
                                    UiButton::new(
                                        ("sc-reset-one", idx),
                                        tr(lang, "settings.shortcut_reset_one"),
                                        fp,
                                    )
                                    .scale(ButtonScale::Sm)
                                    .tone(ButtonTone::Ghost)
                                    .on_click(move |_, w, cx| reset_cb(reset_id.clone(), w, cx)),
                                )
                            })
                            .child(keycap_btn),
                    );
                if idx + 1 < total {
                    row = row
                        .border_b_1()
                        .border_color(Palette::hsla_alpha(fp.edge(), 0.45));
                }
                sc_group = sc_group.child(row);
            }
            body = body.child(sc_group);
        }
        SettingsTab::Export => {
            let u_cov = on_update_prefs.clone();
            let u_toc = on_update_prefs.clone();
            let open_tpl_dir = on_open_dir.clone();
            let browse_typst = on_browse_typst.clone();
            let redetect_typst = on_redetect_typst.clone();
            let clear_typst = on_clear_typst_path.clone();

            let typst_summary = match typst_status {
                TypstAvailability::Checking => tr(lang, "export.typst_checking"),
                TypstAvailability::Found { version, path } => {
                    let ready = tr(lang, "export.typst_ready").replace("%{version}", version);
                    format!("{ready} · {}", path.display())
                }
                TypstAvailability::Missing => tr(lang, "export.typst_missing"),
            };
            let typst_ctrl = div()
                .flex()
                .flex_col()
                .items_end()
                .max_w(px(290.))
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(match typst_status {
                            TypstAvailability::Found { .. } => fp.success,
                            TypstAvailability::Missing => fp.warning,
                            TypstAvailability::Checking => fp.muted,
                        }))
                        .truncate()
                        .child(typst_summary),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            UiButton::new(
                                "settings-typst-browse",
                                tr(lang, "export.typst_browse"),
                                fp,
                            )
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .icon(IconName::FolderOpen)
                            .on_click(move |_, w, cx| browse_typst(w, cx)),
                        )
                        .child(
                            UiButton::new(
                                "settings-typst-redetect",
                                tr(lang, "export.typst_redetect"),
                                fp,
                            )
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Ghost)
                            .editor_icon("refresh")
                            .on_click(move |_, w, cx| redetect_typst(w, cx)),
                        )
                        .when(!prefs.typst_bin_path.trim().is_empty(), |d| {
                            d.child(
                                UiButton::new(
                                    "settings-typst-clear",
                                    tr(lang, "settings.typst_cli_clear"),
                                    fp,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .on_click(move |_, w, cx| clear_typst(w, cx)),
                            )
                        }),
                );

            let selected = templates
                .iter()
                .find(|t| t.id == prefs.default_typst_template);
            let tpl_wrap = div()
                .flex()
                .flex_col()
                .items_end()
                .max_w(px(260.))
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(if selected.is_some() {
                            fp.ink
                        } else {
                            fp.danger
                        }))
                        .truncate()
                        .child(
                            selected
                                .map(|t| t.display_name(english).to_owned())
                                .unwrap_or_else(|| tr(lang, "gallery.missing")),
                        ),
                )
                .child(
                    UiButton::new("settings-template-library", tr(lang, "gallery.browse"), fp)
                        .tone(ButtonTone::Secondary)
                        .disabled(export_running)
                        .on_click(move |_, w, cx| on_template_library(w, cx)),
                );

            body = body
                .child(
                    setting_group(
                        "set-grp-export-defaults",
                        Some(tr(lang, "settings.sec_typst_defaults").into()),
                    )
                    .child(setting_row(
                        tr(lang, "settings.default_template"),
                        tr(lang, "settings.default_template_desc"),
                        fp,
                        tpl_wrap,
                    ))
                    .child(setting_row(
                        tr(lang, "export.show_cover"),
                        tr(lang, "settings.default_cover_desc"),
                        fp,
                        UiSwitch::new("set-def-cov", prefs.default_show_cover).on_toggle(
                            move |v, w, cx| {
                                u_cov(Box::new(move |p| p.default_show_cover = v), w, cx);
                            },
                        ),
                    ))
                    .child(
                        setting_row(
                            tr(lang, "export.show_toc"),
                            tr(lang, "settings.default_toc_desc"),
                            fp,
                            UiSwitch::new("set-def-toc", prefs.default_show_toc).on_toggle(
                                move |v, w, cx| {
                                    u_toc(Box::new(move |p| p.default_show_toc = v), w, cx);
                                },
                            ),
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-export-typst-cli",
                        Some(tr(lang, "settings.typst_cli").into()),
                    )
                    .child(
                        setting_row(
                            tr(lang, "settings.typst_cli"),
                            tr(lang, "settings.typst_cli_desc"),
                            fp,
                            typst_ctrl,
                        )
                        .border_b_0(),
                    ),
                )
                .child(
                    setting_group(
                        "set-grp-export-templates",
                        Some(tr(lang, "settings.sec_custom_templates").into()),
                    )
                    .child(
                        setting_row(
                            tr(lang, "settings.open_templates_dir"),
                            tr(lang, "settings.open_templates_dir_desc"),
                            fp,
                            UiButton::new(
                                "settings-open-templates-dir",
                                tr(lang, "settings.open_templates_btn"),
                                fp,
                            )
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .editor_icon("folder")
                            .on_click(move |_, w, cx| {
                                open_tpl_dir(SettingsDirTarget::Templates, w, cx);
                            }),
                        )
                        .border_b_0(),
                    ),
                );
        }
        SettingsTab::Updates => {
            let u_auto_upd = on_update_prefs.clone();
            let u_clear_skip = on_update_prefs.clone();

            let mode_lbl = match install_kind {
                InstallKind::Installer => tr(lang, "settings.install_mode_installer"),
                InstallKind::Portable => tr(lang, "settings.install_mode_portable"),
            };
            let ver_title = format!(
                "{}: v{} · {}",
                tr(lang, "settings.current_version"),
                CURRENT_VERSION,
                mode_lbl
            );
            let (status_desc, has_actionable_update, is_checking) = match update_state {
                UpdateState::Idle => (tr(lang, "update.status_idle"), false, false),
                UpdateState::Checking { .. } => (tr(lang, "update.status_checking"), false, true),
                UpdateState::UpToDate { checked_at } => (
                    format!(
                        "{} ({})",
                        tr(lang, "update.up_to_date"),
                        tr_name(lang, "update.checked_at", checked_at)
                    ),
                    false,
                    false,
                ),
                UpdateState::NoReleaseYet => (tr(lang, "update.no_release"), false, false),
                UpdateState::Available(r) => (
                    tr_name(lang, "update.status_available", &r.version.to_string()),
                    true,
                    false,
                ),
                UpdateState::Downloading { release, .. } => (
                    tr_name(
                        lang,
                        "update.status_downloading",
                        &release.version.to_string(),
                    ),
                    true,
                    false,
                ),
                UpdateState::ReadyToInstall(s) => (
                    tr_name(lang, "update.status_ready", &s.release.version.to_string()),
                    true,
                    false,
                ),
                UpdateState::Error { message, release } => {
                    (message.clone(), release.is_some(), false)
                }
            };
            let upd_action_btn = if has_actionable_update {
                UiButton::new(
                    "settings-view-update",
                    tr(lang, "settings.view_update_btn"),
                    fp,
                )
                .scale(ButtonScale::Sm)
                .tone(ButtonTone::Primary)
                .on_click(move |_, w, cx| on_open_update_dialog(w, cx))
            } else {
                UiButton::new(
                    "settings-check-updates",
                    tr(lang, "settings.check_updates_btn"),
                    fp,
                )
                .scale(ButtonScale::Sm)
                .tone(ButtonTone::Secondary)
                .editor_icon("refresh")
                .disabled(is_checking)
                .on_click(move |_, w, cx| on_check_updates(w, cx))
            };

            let skipped_ver = prefs.skipped_update_version.as_deref();
            let mut prefs_grp = setting_group(
                "set-grp-updates-prefs",
                Some(tr(lang, "settings.sec_update_prefs").into()),
            )
            .child(
                setting_row(
                    tr(lang, "settings.auto_check_updates"),
                    tr(lang, "settings.auto_check_updates_desc"),
                    fp,
                    UiSwitch::new("set-auto-updates", prefs.auto_check_updates).on_toggle(
                        move |v, w, cx| {
                            u_auto_upd(Box::new(move |p| p.auto_check_updates = v), w, cx);
                        },
                    ),
                )
                .when(skipped_ver.is_none(), |r| r.border_b_0()),
            );
            if let Some(ver) = skipped_ver {
                prefs_grp = prefs_grp.child(
                    setting_row(
                        tr_name(lang, "settings.skipped_version_title", ver),
                        tr(lang, "settings.skipped_version_desc"),
                        fp,
                        UiButton::new(
                            "settings-clear-skipped",
                            tr(lang, "settings.clear_skipped_btn"),
                            fp,
                        )
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .on_click(move |_, w, cx| {
                            u_clear_skip(Box::new(|p| p.skipped_update_version = None), w, cx);
                        }),
                    )
                    .border_b_0(),
                );
            }

            body = body
                .child(
                    setting_group(
                        "set-grp-updates-status",
                        Some(tr(lang, "settings.sec_update_status").into()),
                    )
                    .child(setting_row(ver_title, status_desc, fp, upd_action_btn))
                    .child(
                        setting_row(
                            tr(lang, "settings.update_source"),
                            tr_name(lang, "settings.update_source_desc", GITHUB_REPO),
                            fp,
                            UiButton::new(
                                "settings-open-releases",
                                tr(lang, "settings.open_releases_btn"),
                                fp,
                            )
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .editor_icon("github")
                            .on_click(|_, _, cx| cx.open_url(RELEASES_PAGE_URL)),
                        )
                        .border_b_0(),
                    ),
                )
                .child(prefs_grp);
        }
    }

    let right_col = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(fp.paper))
        .rounded_tr(px(13.0))
        .rounded_br(px(13.0))
        .child(
            div()
                .px(inset)
                .pt(if compact { px(10.) } else { px(16.) })
                .pb(if compact { px(8.) } else { px(12.) })
                .border_b_1()
                .border_color(Palette::hsla_alpha(fp.edge(), 0.50))
                .flex()
                .items_start()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(16.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(fp.ink))
                                .child(tab_title),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(fp.muted))
                                .child(tab_subtitle),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(UiKbd::new("Esc", fp).compact())
                        .child(
                            IconButton::new(
                                "close-settings",
                                "close",
                                tr(lang, "dialogs.close"),
                                fp,
                            )
                            .compact()
                            .quiet()
                            .on_click({
                                let c_btn = on_close.clone();
                                move |_, w, cx| c_btn(w, cx)
                            }),
                        ),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(body)
                .vertical_scrollbar(scroll_handle),
        );

    let modal = div()
        .id("settings-modal-body")
        .w(modal_w)
        .h(modal_h)
        .bg(rgb(fp.paper))
        .border_1()
        .border_color(base.floating_border())
        .rounded(px(RADIUS_XL))
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(nav)
        .child(right_col);

    div()
        .id("settings-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(Palette::hsla_alpha(
            0x000000,
            if base.dark { 0.36 } else { 0.14 },
        ))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, w, cx| on_close(w, cx))
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(modal)
}

/// Render a clean, airy Settings row with a primary title, subtle description,
/// and right-aligned control slot.
fn setting_row(
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    fp: Palette,
    control: impl IntoElement,
) -> Div {
    let desc: SharedString = desc.into();
    div()
        .w_full()
        .py(px(11.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .border_b_1()
        .border_color(Palette::hsla_alpha(fp.edge(), 0.45))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(fp.ink))
                        .child(title.into()),
                )
                .when(!desc.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(fp.quiet_text()))
                            .child(desc),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(control))
}

/// GPUI Kit [`GroupBox`] configured for Settings sections (outlined card with
/// compact internal padding so [`setting_row`] dividers align cleanly).
fn setting_group_box(
    id: impl Into<ElementId>,
    title: Option<SharedString>,
    fp: Palette,
) -> GroupBox {
    let mut content = StyleRefinement::default();
    content.padding.left = Some(px(14.0).into());
    content.padding.right = Some(px(14.0).into());
    content.padding.top = Some(px(2.0).into());
    content.padding.bottom = Some(px(2.0).into());
    content.gap.width = Some(px(0.0).into());
    content.gap.height = Some(px(0.0).into());
    content.border_color = Some(fp.hairline_border());
    content.corner_radii.top_left = Some(px(RADIUS_LG).into());
    content.corner_radii.top_right = Some(px(RADIUS_LG).into());
    content.corner_radii.bottom_right = Some(px(RADIUS_LG).into());
    content.corner_radii.bottom_left = Some(px(RADIUS_LG).into());

    let mut title_style = StyleRefinement::default();
    title_style.text.font_size = Some(px(13.0).into());

    let mut gb = GroupBox::new()
        .id(id)
        .outline()
        .mt(px(10.0))
        .gap(px(6.0))
        .title_style(title_style)
        .content_style(content);
    if let Some(title) = title {
        gb = gb.title(title);
    }
    gb
}

fn theme_swatch_grid(
    prefs: &Preferences,
    dark: bool,
    english: bool,
    custom_themes: &[(String, String, Palette)],
    on_update_prefs: &PrefsMutCb,
) -> Div {
    let mut cards: Vec<(String, String, Palette)> = THEME_FAMILIES
        .iter()
        .map(|fam| {
            let pal = if dark { fam.dark } else { fam.light };
            let name = if english { fam.name_en } else { fam.name_zh };
            (fam.id.to_owned(), name.to_owned(), pal)
        })
        .collect();
    for (cid, cname, cpal) in custom_themes {
        cards.push((cid.clone(), cname.clone(), *cpal));
    }

    let mut grid = div().flex().flex_wrap().gap(px(10.0)).pb(px(6.0));
    for (idx, (theme_id, label, preview_pal)) in cards.into_iter().enumerate() {
        let selected = prefs.theme_family == theme_id;
        let upd = on_update_prefs.clone();
        grid =
            grid.child(
                Button::new(("theme", idx))
                    .ghost()
                    .h(px(74.0))
                    .w(px(126.0))
                    .p(px(0.0))
                    .rounded(px(RADIUS_LG))
                    .overflow_hidden()
                    .accessibility_label(label.clone())
                    .bg(rgb(preview_pal.paper))
                    .text_color(rgb(preview_pal.ink))
                    .border(px(if selected { 2.0 } else { 1.0 }))
                    .border_color(if selected {
                        rgb(preview_pal.accent).into()
                    } else {
                        preview_pal.hairline_border()
                    })
                    .when(selected, |b| b.shadow_xs())
                    .cursor_pointer()
                    .on_click(move |_, w, cx| {
                        let id_c = theme_id.clone();
                        upd(Box::new(move |p| p.theme_family = id_c), w, cx);
                    })
                    .child(
                        // Miniature workbench preview: sidebar rail on left + paper canvas on right
                        div()
                            .size_full()
                            .flex()
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h_full()
                                    .bg(rgb(preview_pal.rail()))
                                    .rounded_tl(px(if selected { 6.0 } else { 7.0 }))
                                    .rounded_bl(px(if selected { 6.0 } else { 7.0 }))
                                    .border_r_1()
                                    .border_color(rgb(preview_pal.edge()))
                                    .px(px(6.0))
                                    .py(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .h(px(3.0))
                                            .w(px(14.0))
                                            .rounded_full()
                                            .bg(rgb(preview_pal.accent)),
                                    )
                                    .child(
                                        div()
                                            .h(px(2.5))
                                            .w(px(12.0))
                                            .rounded_full()
                                            .bg(Palette::hsla_alpha(preview_pal.muted, 0.35)),
                                    )
                                    .child(
                                        div()
                                            .h(px(2.5))
                                            .w(px(10.0))
                                            .rounded_full()
                                            .bg(Palette::hsla_alpha(preview_pal.muted, 0.25)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .px(px(9.0))
                                    .py(px(8.0))
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::NORMAL)
                                                    .text_color(rgb(preview_pal.ink))
                                                    .child(label),
                                            )
                                            .when(selected, |d| {
                                                d.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_color(rgb(preview_pal.accent))
                                                        .child(icon("check").with_size(px(13.0))),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .h(px(3.0))
                                                    .w(px(46.0))
                                                    .rounded_full()
                                                    .bg(Palette::hsla_alpha(preview_pal.ink, 0.55)),
                                            )
                                            .child(
                                                div().h(px(2.5)).w(px(68.0)).rounded_full().bg(
                                                    Palette::hsla_alpha(preview_pal.muted, 0.28),
                                                ),
                                            ),
                                    ),
                            ),
                    ),
            );
    }
    grid
}

type FontSelectCb = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct FontPickerRowProps<'a> {
    section_idx: usize,
    label: String,
    subtitle: String,
    specimen: &'static str,
    current_pref: &'a str,
    default_label: &'a str,
    effective: &'a str,
    missing: bool,
    choices: &'a [String],
    all_fonts: &'a [String],
    is_open: bool,
    has_bottom_divider: bool,
    search_input: &'a Entity<InputState>,
    search_query: &'a str,
    picker_scroll: &'a ScrollHandle,
    english: bool,
    palette: Palette,
    on_toggle: FontPickerToggleCb,
    on_select: FontSelectCb,
}

fn font_picker_row(props: FontPickerRowProps<'_>) -> impl IntoElement {
    let FontPickerRowProps {
        section_idx,
        label,
        subtitle,
        specimen,
        current_pref,
        default_label,
        effective,
        missing,
        choices,
        all_fonts,
        is_open,
        has_bottom_divider,
        search_input,
        search_query,
        picker_scroll,
        english,
        palette,
        on_toggle,
        on_select,
    } = props;

    let is_auto = current_pref.trim().is_empty();
    let sub_text = if missing {
        if english {
            format!("Not found, using {effective}")
        } else {
            format!("未找到该字体，已回退至 {effective}")
        }
    } else {
        subtitle
    };
    let sub_color = if missing {
        Palette::hsla(palette.warning)
    } else {
        Palette::hsla_alpha(palette.muted, 0.80)
    };

    let tog_btn = on_toggle.clone();
    let trigger = div()
        .id(("font-dd", section_idx))
        .w(px(248.0))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(Palette::hsla(palette.paper))
        .border_1()
        .border_color(Palette::hsla(if is_open {
            palette.accent
        } else {
            palette.edge()
        }))
        .cursor_pointer()
        .hover(move |s| s.bg(Palette::hsla(palette.hover)))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_click(move |_, w, cx| {
            tog_btn(if is_open { None } else { Some(section_idx) }, w, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .font_family(effective.to_owned())
                        .text_size(px(13.5))
                        .text_color(Palette::hsla(palette.ink))
                        .truncate()
                        .child(effective.to_owned()),
                )
                .when(is_auto, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .bg(Palette::hsla(palette.surface))
                            .text_size(px(12.0))
                            .text_color(Palette::hsla(palette.muted))
                            .child(if english { "Default" } else { "默认" }),
                    )
                }),
        )
        .child(ui_icon(
            if is_open {
                IconName::ChevronUp
            } else {
                IconName::ChevronsUpDown
            },
            13.0,
            palette.muted,
        ));

    let mut container = div().w_full().flex().flex_col();
    if has_bottom_divider && !is_open {
        container = container
            .border_b_1()
            .border_color(Palette::hsla_alpha(palette.edge(), 0.45));
    }

    container = container.child(
        div()
            .w_full()
            .py(px(11.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(Palette::hsla(palette.ink))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(sub_color)
                            .child(sub_text),
                    ),
            )
            .child(div().flex_shrink_0().child(trigger)),
    );

    if is_open {
        let query_trimmed = search_query.trim();
        let q_lower = query_trimmed.to_lowercase();
        let total_fonts = all_fonts.len();
        let filtered: Vec<&str> = if q_lower.is_empty() {
            Vec::new()
        } else {
            all_fonts
                .iter()
                .filter(|name| name.to_lowercase().contains(&q_lower))
                .map(String::as_str)
                .collect()
        };
        let count_hint = if q_lower.is_empty() {
            format!("{total_fonts}")
        } else {
            format!("{} / {total_fonts}", filtered.len())
        };

        let make_font_option =
            |id_prefix: &'static str, id_num: usize, font_name: &str, preview_face: bool| {
                let selected = current_pref.trim() == font_name;
                let cb_opt = on_select.clone();
                let tog_opt = on_toggle.clone();
                let val = font_name.to_owned();
                let mut name_div = div()
                    .text_size(px(13.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(Palette::hsla(if selected {
                        palette.accent
                    } else {
                        palette.ink
                    }))
                    .truncate()
                    .child(font_name.to_owned());
                if preview_face {
                    name_div = name_div.font_family(font_name.to_owned());
                }
                let mut right_div = div().flex().items_center().gap(px(8.0)).flex_shrink_0();
                if preview_face {
                    right_div = right_div.child(
                        div()
                            .font_family(font_name.to_owned())
                            .text_size(px(13.0))
                            .text_color(Palette::hsla(palette.muted))
                            .child(specimen),
                    );
                }
                if selected {
                    right_div = right_div.child(ui_icon(IconName::Check, 13.0, palette.accent));
                }
                div()
                    .id((id_prefix, id_num))
                    .w_full()
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if selected {
                        Palette::hsla(palette.accent_soft)
                    } else {
                        transparent_black()
                    })
                    .hover(move |s| {
                        s.bg(Palette::hsla(if selected {
                            palette.accent_soft
                        } else {
                            palette.hover
                        }))
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .on_click(move |_, w, cx| {
                        cb_opt(val.clone(), w, cx);
                        tog_opt(None, w, cx);
                    })
                    .child(name_div)
                    .child(right_div)
            };

        let mut inner_col = div()
            .w_full()
            .flex_shrink_0()
            .pr(px(12.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        if q_lower.is_empty() {
            let cb_auto = on_select.clone();
            let tog_auto = on_toggle.clone();
            inner_col = inner_col.child(
                div()
                    .id(("font-opt", section_idx * 100))
                    .w_full()
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if is_auto {
                        Palette::hsla(palette.accent_soft)
                    } else {
                        transparent_black()
                    })
                    .hover(move |s| {
                        s.bg(Palette::hsla(if is_auto {
                            palette.accent_soft
                        } else {
                            palette.hover
                        }))
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_click(move |_, w, cx| {
                        cb_auto(String::new(), w, cx);
                        tog_auto(None, w, cx);
                    })
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(if is_auto {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(Palette::hsla(if is_auto {
                                palette.accent
                            } else {
                                palette.ink
                            }))
                            .child(if english {
                                "System Default"
                            } else {
                                "跟随系统默认"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(Palette::hsla(palette.muted))
                                    .child(default_label.to_owned()),
                            )
                            .when(is_auto, |d| {
                                d.child(ui_icon(IconName::Check, 13.0, palette.accent))
                            }),
                    ),
            );

            if !choices.is_empty() {
                inner_col = inner_col.child(
                    div()
                        .pt(px(6.0))
                        .pb(px(2.0))
                        .px(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::hsla(palette.muted))
                        .child(if english {
                            "RECOMMENDED"
                        } else {
                            "推荐字体"
                        }),
                );
                for (idx, font_name) in choices.iter().enumerate() {
                    inner_col = inner_col.child(make_font_option(
                        "font-opt",
                        section_idx * 100 + idx + 1,
                        font_name,
                        true,
                    ));
                }
            }

            let sys_count = all_fonts
                .iter()
                .filter(|name| !choices.iter().any(|c| c == *name))
                .count();
            if sys_count > 0 {
                inner_col = inner_col.child(
                    div()
                        .pt(px(8.0))
                        .pb(px(2.0))
                        .px(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::hsla(palette.muted))
                        .child(if english {
                            format!("ALL SYSTEM FONTS ({total_fonts})")
                        } else {
                            format!("全部系统字体 ({total_fonts})")
                        }),
                );
                for (idx, font_name) in all_fonts.iter().enumerate() {
                    if choices.iter().any(|c| c == font_name) {
                        continue;
                    }
                    inner_col = inner_col.child(make_font_option(
                        "font-sys",
                        section_idx * 10_000 + idx,
                        font_name,
                        false,
                    ));
                }
            }
        } else if filtered.is_empty() {
            inner_col = inner_col.child(
                div()
                    .w_full()
                    .py(px(20.0))
                    .flex()
                    .justify_center()
                    .text_size(px(13.5))
                    .text_color(Palette::hsla(palette.muted))
                    .child(if english {
                        "No matching installed fonts"
                    } else {
                        "未找到匹配的已安装字体"
                    }),
            );
        } else {
            let preview_faces = filtered.len() <= 40;
            for (idx, font_name) in filtered.iter().enumerate() {
                inner_col = inner_col.child(make_font_option(
                    "font-sys",
                    section_idx * 10_000 + idx,
                    font_name,
                    preview_faces,
                ));
            }
        }

        let picker = div()
            .w_full()
            .mb(px(8.0))
            .rounded(px(RADIUS_LG))
            .bg(Palette::hsla(palette.paper))
            .border_1()
            .border_color(palette.hairline_border())
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(UiTextField::new(search_input).small().search()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .text_color(Palette::hsla(palette.muted))
                            .child(count_hint),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id(("font-list-scroll", section_idx))
                            .w_full()
                            .max_h(px(210.0))
                            .overflow_y_scroll()
                            .track_scroll(picker_scroll)
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(inner_col),
                    )
                    .vertical_scrollbar(picker_scroll),
            );

        container = container.child(picker);
    }

    container
}
