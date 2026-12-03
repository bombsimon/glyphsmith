//! What a font is exported for, which decides its page format and colours.

use crate::sbf::Project;

/// Coverage at or above this becomes ink on 1-bit screens, below it stays empty.
pub const ONE_BIT_THRESHOLD: u8 = 128;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExportTarget {
    /// Garmin Connect IQ: a BMFont page of white glyphs on opaque black, read by brightness.
    #[default]
    ConnectIq,
    /// BMFont for game engines: white glyphs on a transparent page, read by alpha.
    Bmfont,
    /// Playdate: a 1-bit font table of black glyphs on transparent, in Playdate's own format.
    Playdate,
}

impl ExportTarget {
    pub const ALL: [Self; 3] = [Self::ConnectIq, Self::Bmfont, Self::Playdate];

    /// The target a project is exported for, Connect IQ when unset or unknown.
    pub fn of(project: &Project) -> Self {
        Self::parse(&project.target).unwrap_or_default()
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.name() == name)
    }

    /// How the target is stored in projects and named on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::ConnectIq => "connect-iq",
            Self::Bmfont => "bmfont",
            Self::Playdate => "playdate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ConnectIq => "Garmin Connect IQ",
            Self::Bmfont => "BMFont (game engines)",
            Self::Playdate => "Playdate",
        }
    }

    /// Whether glyphs are reduced to fully on or off pixels.
    pub fn is_one_bit(self) -> bool {
        self == Self::Playdate
    }

    pub fn set_on(self, project: &mut Project) {
        project.target = match self {
            // Left empty so projects without a target stay as snowb wrote them.
            Self::ConnectIq => String::new(),
            other => other.name().to_owned(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_connect_iq() {
        assert_eq!(
            ExportTarget::of(&Project::default()),
            ExportTarget::ConnectIq
        );
        assert_eq!(
            ExportTarget::of(&Project {
                target: "unknown".to_owned(),
                ..Default::default()
            }),
            ExportTarget::ConnectIq
        );
    }

    #[test]
    fn stores_and_reads_back_every_target() {
        for target in ExportTarget::ALL {
            let mut project = Project::default();

            target.set_on(&mut project);

            assert_eq!(ExportTarget::of(&project), target);
        }
    }

    #[test]
    fn leaves_the_default_target_unstored() {
        let mut project = Project::default();

        ExportTarget::ConnectIq.set_on(&mut project);

        assert!(project.target.is_empty());
    }
}
