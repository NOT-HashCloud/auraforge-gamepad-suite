//! 2-Stage Safe Sandbox Hardware Thumbstick Calibration (`0x82`/`0x83` + `0x80`/`0x81` on DualSense,
//! `0x90`..`0x92` on DualShock 4):
//! - Stage 1 writes strictly to Temporary Controller RAM (reverts on unplug/power-cycle).
//! - Live Verification Gate requires resting drift `< 5.0%` and circularity error `< 15.0%`.
//! - Stage 2 commits to Permanent NVS Flash only over wired USB after a double-confirmation lock.
//! - Automatically blocked on DualSense Edge (`0x0DF2`) factory stick modules and over Bluetooth.

use serde::{Deserialize, Serialize};

use crate::ds4::{DS4_V1_PID, DS4_V2_PID};
use crate::dualsense::{DUALSENSE_EDGE_PID, DUALSENSE_PID};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalibrationTargetModel {
    DualSense,
    DualShock4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalibrationError {
    RequiresUsbConnection,
    UnsupportedOnDualSenseEdge,
    UnsupportedProductId(u16),
    InvalidStateTransition,
    RamVerificationNotPassed,
    RestingDriftTooHigh,
    CircularityErrorTooHigh,
    SecondConfirmationRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CalibrationStage {
    #[default]
    Idle,
    SamplingCenter,
    CenterWrittenToRam,
    SamplingRange,
    RamSandboxActive,
    RamVerifiedReadyForNvs,
    AwaitingSecondNvsConfirmation,
    NvsCommitted,
    AbortedNeedsPowerCycle,
}

/// One HID Feature Report operation to be executed by `auraforge-drivers` over wired USB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeatureReportOp {
    SetFeature { report_id: u8, payload: Vec<u8> },
    GetFeature { report_id: u8, length: usize },
}

/// Gated 2-stage stick calibration session enforcing USB-only, Edge lockout, and RAM verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StickCalibrationSession {
    pub model: CalibrationTargetModel,
    pub stage: CalibrationStage,
    pub needs_power_cycle: bool,
    pub verified_drift_pct: Option<f64>,
    pub verified_circ_err_pct: Option<(f64, f64)>,
}

impl StickCalibrationSession {
    /// Validates USB transport and PID before starting any hardware calibration session.
    pub fn new_usb_checked(pid: u16, is_bluetooth: bool) -> Result<Self, CalibrationError> {
        if is_bluetooth {
            return Err(CalibrationError::RequiresUsbConnection);
        }
        if pid == DUALSENSE_EDGE_PID {
            return Err(CalibrationError::UnsupportedOnDualSenseEdge);
        }
        let model = match pid {
            DUALSENSE_PID => CalibrationTargetModel::DualSense,
            DS4_V1_PID | DS4_V2_PID => CalibrationTargetModel::DualShock4,
            other => return Err(CalibrationError::UnsupportedProductId(other)),
        };
        Ok(Self {
            model,
            stage: CalibrationStage::Idle,
            needs_power_cycle: false,
            verified_drift_pct: None,
            verified_circ_err_pct: None,
        })
    }

    /// Stage 1A: Begins stick center sampling (`0x82` on DualSense, `0x90` on DS4).
    pub fn begin_center_sampling(&mut self) -> Result<Vec<FeatureReportOp>, CalibrationError> {
        if !matches!(
            self.stage,
            CalibrationStage::Idle
                | CalibrationStage::CenterWrittenToRam
                | CalibrationStage::RamSandboxActive
                | CalibrationStage::RamVerifiedReadyForNvs
        ) {
            return Err(CalibrationError::InvalidStateTransition);
        }
        self.stage = CalibrationStage::SamplingCenter;
        self.verified_drift_pct = None;
        self.verified_circ_err_pct = None;

        Ok(match self.model {
            CalibrationTargetModel::DualSense => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x01, 0x01, 0x01],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x83,
                    length: 16,
                },
            ],
            CalibrationTargetModel::DualShock4 => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x90,
                    payload: vec![0x90, 0x01, 0x01, 0x01],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x91,
                    length: 16,
                },
            ],
        })
    }

    /// Records a hands-off center sample while in `SamplingCenter`.
    pub fn record_center_sample(&self) -> Result<FeatureReportOp, CalibrationError> {
        if self.stage != CalibrationStage::SamplingCenter {
            return Err(CalibrationError::InvalidStateTransition);
        }
        Ok(match self.model {
            CalibrationTargetModel::DualSense => FeatureReportOp::SetFeature {
                report_id: 0x82,
                payload: vec![0x82, 0x03, 0x01, 0x01],
            },
            CalibrationTargetModel::DualShock4 => FeatureReportOp::SetFeature {
                report_id: 0x90,
                payload: vec![0x90, 0x03, 0x01, 0x01],
            },
        })
    }

    /// Applies the sampled center point into Temporary Controller RAM (reverts on unplug).
    pub fn apply_center_to_temp_ram(&mut self) -> Result<Vec<FeatureReportOp>, CalibrationError> {
        if self.stage != CalibrationStage::SamplingCenter {
            return Err(CalibrationError::InvalidStateTransition);
        }
        self.stage = CalibrationStage::CenterWrittenToRam;
        Ok(match self.model {
            CalibrationTargetModel::DualSense => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x02, 0x01, 0x01],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x83,
                    length: 16,
                },
            ],
            CalibrationTargetModel::DualShock4 => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x90,
                    payload: vec![0x90, 0x02, 0x01, 0x02],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x92,
                    length: 16,
                },
            ],
        })
    }

    /// Stage 1B: Begins outer-ring min/max range sampling (user rotates sticks 360 deg slowly).
    pub fn begin_range_sampling(&mut self) -> Result<Vec<FeatureReportOp>, CalibrationError> {
        if !matches!(
            self.stage,
            CalibrationStage::CenterWrittenToRam | CalibrationStage::Idle
        ) {
            return Err(CalibrationError::InvalidStateTransition);
        }
        self.stage = CalibrationStage::SamplingRange;
        Ok(match self.model {
            CalibrationTargetModel::DualSense => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x01, 0x01, 0x02],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x83,
                    length: 16,
                },
            ],
            CalibrationTargetModel::DualShock4 => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x90,
                    payload: vec![0x90, 0x01, 0x01, 0x02],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x91,
                    length: 16,
                },
            ],
        })
    }

    /// Finishes outer-ring sampling and activates the Temporary RAM sandbox for live testing.
    pub fn apply_range_to_temp_ram(&mut self) -> Result<Vec<FeatureReportOp>, CalibrationError> {
        if self.stage != CalibrationStage::SamplingRange {
            return Err(CalibrationError::InvalidStateTransition);
        }
        self.stage = CalibrationStage::RamSandboxActive;
        Ok(match self.model {
            CalibrationTargetModel::DualSense => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x02, 0x01, 0x02],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x83,
                    length: 16,
                },
            ],
            CalibrationTargetModel::DualShock4 => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x90,
                    payload: vec![0x90, 0x02, 0x01, 0x02],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x92,
                    length: 16,
                },
            ],
        })
    }

    /// Live Verification Gate: unlocks Stage 2 NVS commit only if RAM drift `< 5%` & circularity `< 15%`.
    pub fn verify_ram_sandbox_metrics(
        &mut self,
        max_resting_drift_pct: f64,
        left_circ_err_pct: f64,
        right_circ_err_pct: f64,
    ) -> Result<(), CalibrationError> {
        if !matches!(
            self.stage,
            CalibrationStage::CenterWrittenToRam | CalibrationStage::RamSandboxActive
        ) {
            return Err(CalibrationError::InvalidStateTransition);
        }
        if max_resting_drift_pct >= 5.0 || max_resting_drift_pct < 0.0 {
            return Err(CalibrationError::RestingDriftTooHigh);
        }
        if left_circ_err_pct >= 15.0
            || right_circ_err_pct >= 15.0
            || left_circ_err_pct < 0.0
            || right_circ_err_pct < 0.0
        {
            return Err(CalibrationError::CircularityErrorTooHigh);
        }
        self.verified_drift_pct = Some(max_resting_drift_pct);
        self.verified_circ_err_pct = Some((left_circ_err_pct, right_circ_err_pct));
        self.stage = CalibrationStage::RamVerifiedReadyForNvs;
        Ok(())
    }

    /// First of two required user confirmations before permanent NVS flash write.
    pub fn arm_first_nvs_confirmation(&mut self) -> Result<(), CalibrationError> {
        if self.stage != CalibrationStage::RamVerifiedReadyForNvs {
            return Err(CalibrationError::RamVerificationNotPassed);
        }
        self.stage = CalibrationStage::AwaitingSecondNvsConfirmation;
        Ok(())
    }

    /// Stage 2: Commits verified calibration to permanent NVS flash (`0x80`/`0x81` unlock -> commit -> relock).
    pub fn build_permanent_nvs_commit(
        &mut self,
        second_confirmation_checked: bool,
    ) -> Result<Vec<FeatureReportOp>, CalibrationError> {
        if self.stage != CalibrationStage::AwaitingSecondNvsConfirmation {
            return Err(CalibrationError::RamVerificationNotPassed);
        }
        if !second_confirmation_checked {
            return Err(CalibrationError::SecondConfirmationRequired);
        }
        self.stage = CalibrationStage::NvsCommitted;

        Ok(match self.model {
            CalibrationTargetModel::DualSense => vec![
                // 1. Unlock DualSense NVS write protection
                FeatureReportOp::SetFeature {
                    report_id: 0x80,
                    payload: vec![0x80, 0x03, 0x02, 0x65, 0x32, 0x40, 0x0C],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x81,
                    length: 16,
                },
                // 2. Commit active RAM stick calibration block to NVS
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x02, 0x01, 0x01],
                },
                FeatureReportOp::SetFeature {
                    report_id: 0x82,
                    payload: vec![0x82, 0x02, 0x01, 0x02],
                },
                // 3. Re-lock DualSense NVS immediately
                FeatureReportOp::SetFeature {
                    report_id: 0x80,
                    payload: vec![0x80, 0x03, 0x01],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x81,
                    length: 16,
                },
            ],
            CalibrationTargetModel::DualShock4 => vec![
                FeatureReportOp::SetFeature {
                    report_id: 0x90,
                    payload: vec![0x90, 0x02, 0x01, 0x01],
                },
                FeatureReportOp::GetFeature {
                    report_id: 0x92,
                    length: 16,
                },
            ],
        })
    }

    /// Marks whether the controller requires a USB power-cycle if cancelled mid-sampling.
    pub fn abort_or_disconnect(&mut self) {
        if matches!(
            self.stage,
            CalibrationStage::SamplingCenter | CalibrationStage::SamplingRange
        ) {
            self.needs_power_cycle = true;
            self.stage = CalibrationStage::AbortedNeedsPowerCycle;
        } else {
            self.stage = CalibrationStage::Idle;
        }
    }
}