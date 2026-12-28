//! Terrain Prediction & Extrapolation
//!
//! Phase 6.1: Predict terrain elevation at unobserved locations using
//! inverse distance weighting or a plane fitted by least squares.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Prediction model types
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum PredictionModel {
    LinearRegression,
    InverseDistance,           // Inverse Distance Weighting
}

/// Training sample for regression
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrainingSample {
    pub location: (f32, f32),
    pub elevation: f32,
    pub weight: f32, // Importance weight
}

/// Regression coefficients
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegressionCoefficients {
    pub intercept: f32,
    pub x_coeff: f32,
    pub y_coeff: f32,
    pub x2_coeff: f32,  // For polynomial
    pub y2_coeff: f32,  // For polynomial
    pub xy_coeff: f32,  // For polynomial
    pub r_squared: f32, // Model fit quality
}

impl RegressionCoefficients {
    /// Create new coefficients
    pub fn new() -> Self {
        RegressionCoefficients {
            intercept: 0.0,
            x_coeff: 0.0,
            y_coeff: 0.0,
            x2_coeff: 0.0,
            y2_coeff: 0.0,
            xy_coeff: 0.0,
            r_squared: 0.0,
        }
    }

    /// Predict elevation at location
    pub fn predict(&self, x: f32, y: f32) -> f32 {
        self.intercept +
            self.x_coeff * x +
            self.y_coeff * y +
            self.x2_coeff * x * x +
            self.y2_coeff * y * y +
            self.xy_coeff * x * y
    }
}

impl Default for RegressionCoefficients {
    fn default() -> Self {
        Self::new()
    }
}

/// Prediction result
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElevationPrediction {
    pub location: (f32, f32),
    pub predicted_elevation: f32,
    pub confidence: f32,     // 0.0-1.0
    pub error_estimate: f32, // Estimated standard error
    pub model_used: String,
}

impl ElevationPrediction {
    /// Create prediction
    pub fn new(
        location: (f32, f32),
        elevation: f32,
        confidence: f32,
        error: f32,
        model: &str,
    ) -> Self {
        ElevationPrediction {
            location,
            predicted_elevation: elevation,
            confidence: confidence.clamp(0.0, 1.0),
            error_estimate: error,
            model_used: model.to_string(),
        }
    }
}

/// Terrain predictor
pub struct TerrainPredictor {
    pub model: PredictionModel,
    pub coefficients: RegressionCoefficients,
    pub training_samples: Vec<TrainingSample>,
    pub predictions_cache: HashMap<String, ElevationPrediction>,
    trained: bool,
    residual_std: f32,
}

impl TerrainPredictor {
    /// Create new predictor
    pub fn new(model: PredictionModel) -> Self {
        TerrainPredictor {
            model,
            coefficients: RegressionCoefficients::new(),
            training_samples: Vec::new(),
            predictions_cache: HashMap::new(),
            trained: false,
            residual_std: f32::NAN,
        }
    }

    /// Add training sample
    pub fn add_sample(&mut self, sample: TrainingSample) {
        self.training_samples.push(sample);
        self.predictions_cache.clear(); // Invalidate cache
        self.trained = false;
    }

    /// Fit the plane `z = a + b*x + c*y` by weighted least squares.
    ///
    /// Returns false, leaving the coefficients alone, with fewer than three samples or when
    /// they all lie on one line.
    pub fn train_linear(&mut self) -> bool {
        let samples = || {
            self.training_samples.iter().map(|s| {
                (s.location.0 as f64, s.location.1 as f64, s.elevation as f64, s.weight as f64)
            })
        };
        let total: f64 = samples().map(|s| s.3).sum();
        if self.training_samples.len() < 3 || total.is_nan() || total <= 0.0 {
            return false;
        }
        let mean = |f: &dyn Fn((f64, f64, f64)) -> f64| {
            samples().map(|(x, y, z, w)| w * f((x, y, z))).sum::<f64>() / total
        };
        let (mx, my, mz) = (mean(&|p| p.0), mean(&|p| p.1), mean(&|p| p.2));
        let xx = mean(&|p| (p.0 - mx).powi(2));
        let yy = mean(&|p| (p.1 - my).powi(2));
        let xy = mean(&|p| (p.0 - mx) * (p.1 - my));
        let xz = mean(&|p| (p.0 - mx) * (p.2 - mz));
        let yz = mean(&|p| (p.1 - my) * (p.2 - mz));

        let det = xx * yy - xy * xy;
        if det.is_nan() || det <= 1e-9 * xx * yy {
            return false;
        }
        let b = (xz * yy - yz * xy) / det;
        let c = (yz * xx - xz * xy) / det;
        let a = mz - b * mx - c * my;

        let residual = mean(&|p| (p.2 - (a + b * p.0 + c * p.1)).powi(2));
        let spread = mean(&|p| (p.2 - mz).powi(2));
        self.coefficients = RegressionCoefficients {
            intercept: a as f32,
            x_coeff: b as f32,
            y_coeff: c as f32,
            r_squared: if spread > 0.0 { (1.0 - residual / spread) as f32 } else { 1.0 },
            ..Default::default()
        };
        let n = self.training_samples.len() as f64;
        self.residual_std = if n > 3.0 { (residual * n / (n - 3.0)).sqrt() as f32 } else { f32::NAN };
        self.trained = true;
        true
    }

    /// Predict using inverse distance weighting. The confidence is `1 / (1 + distance to the
    /// nearest sample)`, a rule of thumb.
    pub fn predict_idw(&mut self, x: f32, y: f32, power: f32) -> Option<ElevationPrediction> {
        if self.training_samples.is_empty() {
            return None;
        }

        let cache_key = format!("{x}_{y}_{power}");
        if let Some(cached) = self.predictions_cache.get(&cache_key) {
            return Some(cached.clone());
        }

        let mut weighted_z = 0.0;
        let mut total_weight = 0.0;
        let mut min_distance = f32::INFINITY;

        for sample in &self.training_samples {
            let dx = sample.location.0 - x;
            let dy = sample.location.1 - y;
            let distance = (dx * dx + dy * dy).sqrt();

            if distance < 0.001 {
                // Exact match
                return Some(ElevationPrediction::new(
                    (x, y),
                    sample.elevation,
                    1.0,
                    0.0,
                    "IDW (exact match)",
                ));
            }

            min_distance = min_distance.min(distance);
            let weight = sample.weight / distance.powf(power);
            weighted_z += sample.elevation * weight;
            total_weight += weight;
        }

        let predicted_z = weighted_z / total_weight;
        let confidence = (1.0 / (1.0 + min_distance)).min(1.0);
        // How much the samples behind the prediction disagree with it
        let error = (self
            .training_samples
            .iter()
            .map(|s| {
                let distance = (s.location.0 - x).hypot(s.location.1 - y);
                s.weight / distance.powf(power) * (s.elevation - predicted_z).powi(2)
            })
            .sum::<f32>()
            / total_weight)
            .sqrt();

        let prediction = ElevationPrediction::new(
            (x, y),
            predicted_z,
            confidence,
            error,
            "IDW",
        );

        self.predictions_cache.insert(cache_key, prediction.clone());
        Some(prediction)
    }

    /// Predict from the fitted plane, fitting it first if samples were added since.
    /// `None` when no plane can be fitted.
    ///
    /// The confidence is R² adjusted for the number of samples, and the error the standard
    /// deviation of the residuals. Three samples always fit exactly, so they give a confidence
    /// of 0 and an error of NaN.
    pub fn predict_regression(&mut self, x: f32, y: f32) -> Option<ElevationPrediction> {
        if !self.trained && !self.train_linear() {
            return None;
        }
        let n = self.training_samples.len() as f32;
        let confidence = if n > 3.0 {
            1.0 - (1.0 - self.coefficients.r_squared) * (n - 1.0) / (n - 3.0)
        } else {
            0.0
        };
        Some(ElevationPrediction::new(
            (x, y),
            self.coefficients.predict(x, y),
            confidence,
            self.residual_std,
            "Linear Regression",
        ))
    }

    /// Get predictor statistics
    pub fn statistics(&self) -> PredictionStatistics {
        PredictionStatistics {
            training_samples: self.training_samples.len() as u32,
            model_r_squared: self.coefficients.r_squared,
            cached_predictions: self.predictions_cache.len() as u32,
        }
    }
}

impl Default for TerrainPredictor {
    fn default() -> Self {
        Self::new(PredictionModel::LinearRegression)
    }
}

/// Prediction statistics
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PredictionStatistics {
    pub training_samples: u32,
    pub model_r_squared: f32,
    pub cached_predictions: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_training_sample() {
        let sample = TrainingSample {
            location: (1.0, 2.0),
            elevation: 3.0,
            weight: 1.0,
        };

        assert_eq!(sample.location, (1.0, 2.0));
        assert_eq!(sample.elevation, 3.0);
    }

    #[test]
    fn test_regression_coefficients() {
        let coeff = RegressionCoefficients::new();
        let prediction = coeff.predict(1.0, 2.0);
        assert_eq!(prediction, 0.0); // All zeros
    }

    #[test]
    fn test_elevation_prediction() {
        let pred = ElevationPrediction::new((1.0, 2.0), 5.0, 0.9, 0.1, "test");
        assert_eq!(pred.location, (1.0, 2.0));
        assert_eq!(pred.predicted_elevation, 5.0);
    }

    #[test]
    fn test_terrain_predictor() {
        let mut predictor = TerrainPredictor::new(PredictionModel::LinearRegression);
        let sample = TrainingSample {
            location: (1.0, 2.0),
            elevation: 5.0,
            weight: 1.0,
        };

        predictor.add_sample(sample);
        assert_eq!(predictor.training_samples.len(), 1);
    }

    #[test]
    fn test_predictor_idw() {
        let mut predictor = TerrainPredictor::new(PredictionModel::InverseDistance);
        predictor.add_sample(TrainingSample {
            location: (0.0, 0.0),
            elevation: 100.0,
            weight: 1.0,
        });
        predictor.add_sample(TrainingSample {
            location: (10.0, 0.0),
            elevation: 200.0,
            weight: 1.0,
        });

        let prediction = predictor.predict_idw(5.0, 0.0, 2.0);
        assert!(prediction.is_some());
    }

    #[test]
    fn test_predictor_statistics() {
        let mut predictor = TerrainPredictor::default();
        predictor.add_sample(TrainingSample {
            location: (1.0, 2.0),
            elevation: 5.0,
            weight: 1.0,
        });

        let stats = predictor.statistics();
        assert_eq!(stats.training_samples, 1);
    }

    #[test]
    fn test_regression_recovers_a_tilted_plane() {
        let mut predictor = TerrainPredictor::default();
        // x and y correlated, weights uneven
        for (x, y, weight) in [(0.0, 0.0, 1.0), (1.0, 1.0, 2.0), (2.0, 1.0, 0.5), (3.0, 4.0, 3.0)] {
            assert!(predictor.predict_regression(5.0, 7.0).is_none() || predictor.training_samples.len() >= 3);
            predictor.add_sample(TrainingSample {
                location: (x, y),
                elevation: 10.0 + 2.0 * x - 3.0 * y,
                weight,
            });
        }
        let prediction = predictor.predict_regression(5.0, 7.0).unwrap();
        assert!((prediction.predicted_elevation - -1.0).abs() < 1e-3);
        assert!(prediction.confidence > 0.999 && prediction.error_estimate < 1e-3);
    }

    #[test]
    fn test_regression_refuses_samples_on_one_line() {
        let mut predictor = TerrainPredictor::default();
        for i in 0..5 {
            let x = i as f32;
            predictor.add_sample(TrainingSample { location: (x, 2.0 * x), elevation: x, weight: 1.0 });
        }
        assert!(predictor.predict_regression(1.0, 1.0).is_none());
    }
}
