//! カルテの定型語彙と候補の絞り込み。観察履歴や本人の設定は保持しない。
//! Chiasma の `chia_karte.rs` から抽出。既存のファイル形式と選択肢の順序を維持する。

pub const SCHEMA_VERSION: u64 = 2;
pub const MAX_ENTRIES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KarteCategory {
    WorkPreference,
    Strength,
    GrowthArea,
    DecisionTendency,
    GoodHabit,
    ImprovableHabit,
}

impl KarteCategory {
    pub const ALL: [Self; 6] = [
        Self::WorkPreference,
        Self::Strength,
        Self::GrowthArea,
        Self::DecisionTendency,
        Self::GoodHabit,
        Self::ImprovableHabit,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WorkPreference => "work_preference",
            Self::Strength => "strength",
            Self::GrowthArea => "growth_area",
            Self::DecisionTendency => "decision_tendency",
            Self::GoodHabit => "good_habit",
            Self::ImprovableHabit => "improvable_habit",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::WorkPreference => "作業傾向",
            Self::Strength => "強み",
            Self::GrowthArea => "伸ばせる余地",
            Self::DecisionTendency => "判断傾向",
            Self::GoodHabit => "良い習慣",
            Self::ImprovableHabit => "改善できる習慣",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "work_preference" => Some(Self::WorkPreference),
            "strength" => Some(Self::Strength),
            "growth_area" => Some(Self::GrowthArea),
            "decision_tendency" => Some(Self::DecisionTendency),
            "good_habit" => Some(Self::GoodHabit),
            "improvable_habit" => Some(Self::ImprovableHabit),
            _ => None,
        }
    }
}

pub struct CanonicalTraitTemplate {
    pub topic: &'static str,
    pub category: KarteCategory,
    pub observation: &'static str,
    pub evidence_summary: &'static str,
    pub guidance_strategy: &'static str,
    pub allowed_observations: &'static [&'static str],
    aliases: &'static [&'static str],
    alternative: &'static str,
}

pub const CANONICAL_TRAITS: &[CanonicalTraitTemplate] = &[
    CanonicalTraitTemplate {
        topic: "parallel_task_load",
        category: KarteCategory::ImprovableHabit,
        observation: "同時進行中の未完了作業が増えると停滞が生じやすい傾向",
        evidence_summary: "複数の停滞タスクが重なった作業状態から抽象化",
        guidance_strategy: "終わりかけの作業を優先して完了させながら進める",
        allowed_observations: &[
            "同時進行中の未完了作業が増えると停滞が生じやすい傾向",
            "同時進行タスクが多いと停滞しやすい傾向",
            "複数タスクの並行進行でも停滞しにくい傾向",
        ],
        aliases: &[
            "広げすぎず完了間近の作業を先に片付ける",
            "終わりかけの作業を先に完了させる",
        ],
        alternative: "並行作業の優先順位を保ちつつ進める",
    },
    CanonicalTraitTemplate {
        topic: "steady_completion",
        category: KarteCategory::GoodHabit,
        observation: "完了間近の作業を滞りなく収束させる傾向",
        evidence_summary: "停滞なしで完了確認段階へ到達した作業状態から抽象化",
        guidance_strategy: "現在の完了ペースを維持しつつ次の優先作業へ進む",
        allowed_observations: &[
            "完了間近の作業を滞りなく収束させる傾向",
            "完了間近の作業は状況により収束に時間を要する傾向",
        ],
        aliases: &[],
        alternative: "完了間近の作業を優先して区切りをつける",
    },
    CanonicalTraitTemplate {
        topic: "verification_first",
        category: KarteCategory::Strength,
        observation: "検証・品質確認を伴って着実に完了へ導く強み",
        evidence_summary: "手戻りなく検証工程を通過した成果実績から抽象化",
        guidance_strategy: "検証済み工程を活かして独立調査を並行させる",
        allowed_observations: &[
            "検証・品質確認を伴って着実に完了へ導く強み",
            "迅速な実装を優先し検証は後段に回す傾向",
        ],
        aliases: &[],
        alternative: "実装後に集中して検証工程を確保する",
    },
    CanonicalTraitTemplate {
        topic: "careful_triage",
        category: KarteCategory::GrowthArea,
        observation: "着手前の切り分けを丁寧に行うことで手戻りを減らせる余地",
        evidence_summary: "再試行や手戻りが発生した成果実績から抽象化",
        guidance_strategy: "修正着手前に調査役で論点を整理してから進める",
        allowed_observations: &[
            "着手前の切り分けを丁寧に行うことで手戻りを減らせる余地",
            "着手前の論点整理を十分に行ってから進める傾向",
        ],
        aliases: &[],
        alternative: "小単位の試行と確認を繰り返しながら進める",
    },
    CanonicalTraitTemplate {
        topic: "small_pr",
        category: KarteCategory::GoodHabit,
        observation: "小さなPRに分割して進める習慣",
        evidence_summary: "作業粒度の傾向から抽象化",
        guidance_strategy: "小単位での分割維持を支援する",
        allowed_observations: &[
            "小さなPRに分割して進める習慣",
            "検証完了後に小単位でPR化する習慣",
            "関連変更をまとめて大きめの単位で進める傾向",
        ],
        aliases: &["分割維持を支援"],
        alternative: "変更範囲のまとまりを意識して区切りを提案する",
    },
    CanonicalTraitTemplate {
        topic: "review_granularity",
        category: KarteCategory::DecisionTendency,
        observation: "小さな単位での確認を好む傾向",
        evidence_summary: "確認粒度の傾向から抽象化",
        guidance_strategy: "完了間近の小単位から提示する",
        allowed_observations: &[
            "小さな単位での確認を好む傾向",
            "小さな単位での確認を好む",
            "全体が揃った段階での一括確認を好む傾向",
        ],
        aliases: &[],
        alternative: "全体像と主要変更点をまとめて提示する",
    },
    CanonicalTraitTemplate {
        topic: "e2e_habit",
        category: KarteCategory::GoodHabit,
        observation: "小単位で検証する習慣",
        evidence_summary: "検証粒度の傾向から抽象化",
        guidance_strategy: "小単位の検証を優先して進める",
        allowed_observations: &["小単位で検証する習慣", "統合段階でまとめて検証する傾向"],
        aliases: &[],
        alternative: "主要フローの統合検証を重点的に支援する",
    },
    CanonicalTraitTemplate {
        topic: "focus_single_task",
        category: KarteCategory::WorkPreference,
        observation: "単一タスクに集中して完了させる進め方を好む傾向",
        evidence_summary: "作業切替の傾向から抽象化",
        guidance_strategy: "現在進行中の作業を完了させてから次の課題へ進む",
        allowed_observations: &[
            "単一タスクに集中して完了させる進め方を好む傾向",
            "複数タスクを切り替えながら並行して進める傾向",
        ],
        aliases: &[],
        alternative: "並行タスク間の切り替え負荷を抑える整理を提案する",
    },
    CanonicalTraitTemplate {
        topic: "concise_updates",
        category: KarteCategory::WorkPreference,
        observation: "要点を絞った簡潔な進捗共有を好む傾向",
        evidence_summary: "確認やり取りの傾向から抽象化",
        guidance_strategy: "結論と次の一手を簡潔に提示する",
        allowed_observations: &[
            "要点を絞った簡潔な進捗共有を好む傾向",
            "背景や判断根拠を含めた丁寧な進捗共有を好む傾向",
        ],
        aliases: &[],
        alternative: "判断根拠と選択肢を整理して提示する",
    },
];

#[must_use]
pub fn canonical_inferred_trait(topic: &str) -> Option<&'static CanonicalTraitTemplate> {
    CANONICAL_TRAITS.iter().find(|t| t.topic == topic)
}

/// 保存時の文言が複数あっても、受け手へは意味が同じ選択肢を一つだけ渡す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Primary,
    Alternative,
}

impl CanonicalTraitTemplate {
    pub fn strategies(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.guidance_strategy)
            .chain(self.aliases.iter().copied())
            .chain(std::iter::once(self.alternative))
    }

    /// 既知の文言に完全一致した場合だけ、定型文自体を返す。
    #[must_use]
    pub fn guidance(&self, text: &str) -> Option<&'static str> {
        self.strategies().find(|strategy| *strategy == text)
    }

    #[must_use]
    pub fn choice(&self, text: &str) -> Option<Choice> {
        if text == self.alternative {
            Some(Choice::Alternative)
        } else if text == self.guidance_strategy || self.aliases.contains(&text) {
            Some(Choice::Primary)
        } else {
            None
        }
    }
}

/// 共有できる内容は定型の項目と選択肢だけ。承認や送信の権限を引き継がない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suggestion {
    pub topic: &'static str,
    pub choice: Choice,
}

/// 抑止や矛盾は入力順にかかわらず優先する。未登録の文章は結果にも一時リストにも残さない。
pub fn suggestions<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
    suppressed: impl IntoIterator<Item = &'a str>,
) -> Vec<Suggestion> {
    let mut blocked: std::collections::HashSet<_> = suppressed
        .into_iter()
        .filter_map(canonical_inferred_trait)
        .map(|t| t.topic)
        .collect();
    let mut result = Vec::<Suggestion>::new();
    for (topic, text) in entries {
        let Some(template) = canonical_inferred_trait(topic) else {
            continue;
        };
        let Some(choice) = template.choice(text) else {
            continue;
        };
        if let Some(existing) = result.iter().find(|s| s.topic == topic) {
            if existing.choice != choice {
                blocked.insert(template.topic);
            }
        } else {
            result.push(Suggestion {
                topic: template.topic,
                choice,
            });
        }
    }
    result.retain(|s| !blocked.contains(s.topic));
    result
}

#[cfg(test)]
mod tests {
    use super::{canonical_inferred_trait, suggestions, Choice, Suggestion, CANONICAL_TRAITS};
    use std::collections::HashSet;

    #[test]
    fn schema_two_templates_have_unique_topics_and_unambiguous_choices() {
        let mut topics = HashSet::new();
        let mut count = 0;
        for t in CANONICAL_TRAITS {
            assert!(topics.insert(t.topic));
            assert!(t.allowed_observations.contains(&t.observation));
            let mut strategies = HashSet::new();
            for text in t.strategies() {
                count += 1;
                assert!(strategies.insert(text));
                assert_eq!(t.guidance(text), Some(text));
                assert_eq!(t.choice(&format!("{text} ")), None);
                assert_eq!(suggestions([(t.topic, text)], []).len(), 1);
            }
            assert_eq!(t.choice(t.guidance_strategy), Some(Choice::Primary));
            assert_eq!(t.choice(t.alternative), Some(Choice::Alternative));
        }
        assert_eq!((topics.len(), count), (9, 21));
    }

    #[test]
    fn ignored_text_and_aliases_cannot_override_suppression_or_conflicts(
    ) -> Result<(), &'static str> {
        let topic = "small_pr";
        let t = canonical_inferred_trait(topic).ok_or("small_pr が見つかりません")?;
        let alias = "分割維持を支援";
        let entries = [
            (topic, alias),
            (topic, t.guidance_strategy),
            (topic, "自由文"),
            ("未登録", alias),
        ];
        assert_eq!(
            suggestions(entries, []),
            [Suggestion {
                topic,
                choice: Choice::Primary
            }]
        );
        assert_eq!(suggestions(entries, [topic]), Vec::<Suggestion>::new());
        let other = [(topic, t.alternative)];
        assert_eq!(
            suggestions(entries.into_iter().chain(other), []),
            Vec::<Suggestion>::new()
        );
        assert_eq!(
            suggestions(other.into_iter().chain(entries), []),
            Vec::<Suggestion>::new()
        );
        assert_eq!(
            suggestions([(topic, "自由文")], []),
            Vec::<Suggestion>::new()
        );
        Ok(())
    }
}
