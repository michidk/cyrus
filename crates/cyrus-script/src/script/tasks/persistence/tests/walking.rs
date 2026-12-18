//! Walking contracts.
use super::*;

#[test]
fn walk_backward_matches_the_original_routine() {
    use crate::script::{
        locomotion::BackwardState,
        tasks::{AnimationCall, LocomotionAdmission, LocomotionCall, MotionCall},
    };
    use cyrus_assets::animation::Animations;
    use cyrus_world::animation::ActorAnimation;
    // Rows from the original routine run in an emulator with duration 1: heading, step counter,
    // `attr_step_type`, `attr_backward_walk`, `attr_backward_speed`, frame scale, resulting position, packed counter byte.
    let rows: Vec<[i64; 10]> = serde_json::from_str(
        r#"[
[0,0,0,8,3,256,0,0,-2048,64],
[0,0,0,8,3,100,0,0,-800,64],
[0,0,0,24,3,256,0,0,-6144,64],
[0,0,0,24,3,100,0,0,-2400,64],
[0,0,0,0,6,256,0,0,-3,64],
[0,0,0,0,6,100,0,0,-1,64],
[0,0,0,0,0,256,0,0,0,64],
[0,0,0,0,0,100,0,0,0,64],
[0,0,1,8,3,256,0,0,-512,64],
[0,0,1,8,3,100,0,0,-200,64],
[0,0,1,24,3,256,0,0,-1536,64],
[0,0,1,24,3,100,0,0,-600,64],
[0,0,1,0,6,256,0,0,0,64],
[0,0,1,0,6,100,0,0,0,64],
[0,0,1,0,0,256,0,0,0,64],
[0,0,1,0,0,100,0,0,0,64],
[0,0,2,8,3,256,0,0,0,64],
[0,0,2,8,3,100,0,0,0,64],
[0,0,2,24,3,256,0,0,0,64],
[0,0,2,24,3,100,0,0,0,64],
[0,0,2,0,6,256,0,0,0,64],
[0,0,2,0,6,100,0,0,0,64],
[0,0,2,0,0,256,0,0,0,64],
[0,0,2,0,0,100,0,0,0,64],
[0,0,3,8,3,256,0,0,0,64],
[0,0,3,8,3,100,0,0,0,64],
[0,0,3,24,3,256,0,0,0,64],
[0,0,3,24,3,100,0,0,0,64],
[0,0,3,0,6,256,0,0,0,64],
[0,0,3,0,6,100,0,0,0,64],
[0,0,3,0,0,256,0,0,0,64],
[0,0,3,0,0,100,0,0,0,64],
[0,1,0,8,3,256,0,0,-2048,128],
[0,1,0,8,3,100,0,0,-800,128],
[0,1,0,24,3,256,0,0,-6144,128],
[0,1,0,24,3,100,0,0,-2400,128],
[0,1,0,0,6,256,0,0,-3,128],
[0,1,0,0,6,100,0,0,-1,128],
[0,1,0,0,0,256,0,0,0,128],
[0,1,0,0,0,100,0,0,0,128],
[0,1,1,8,3,256,0,0,-682,128],
[0,1,1,8,3,100,0,0,-266,128],
[0,1,1,24,3,256,0,0,-2048,128],
[0,1,1,24,3,100,0,0,-800,128],
[0,1,1,0,6,256,0,0,-1,128],
[0,1,1,0,6,100,0,0,0,128],
[0,1,1,0,0,256,0,0,0,128],
[0,1,1,0,0,100,0,0,0,128],
[0,1,2,8,3,256,0,0,-680,128],
[0,1,2,8,3,100,0,0,-265,128],
[0,1,2,24,3,256,0,0,-2040,128],
[0,1,2,24,3,100,0,0,-796,128],
[0,1,2,0,6,256,0,0,0,128],
[0,1,2,0,6,100,0,0,0,128],
[0,1,2,0,0,256,0,0,0,128],
[0,1,2,0,0,100,0,0,0,128],
[0,1,3,8,3,256,0,0,0,128],
[0,1,3,8,3,100,0,0,0,128],
[0,1,3,24,3,256,0,0,0,128],
[0,1,3,24,3,100,0,0,0,128],
[0,1,3,0,6,256,0,0,0,128],
[0,1,3,0,6,100,0,0,0,128],
[0,1,3,0,0,256,0,0,0,128],
[0,1,3,0,0,100,0,0,0,128],
[0,2,0,8,3,256,0,0,-2048,192],
[0,2,0,8,3,100,0,0,-800,192],
[0,2,0,24,3,256,0,0,-6144,192],
[0,2,0,24,3,100,0,0,-2400,192],
[0,2,0,0,6,256,0,0,-3,192],
[0,2,0,0,6,100,0,0,-1,192],
[0,2,0,0,0,256,0,0,0,192],
[0,2,0,0,0,100,0,0,0,192],
[0,2,1,8,3,256,0,0,-1024,192],
[0,2,1,8,3,100,0,0,-400,192],
[0,2,1,24,3,256,0,0,-3072,192],
[0,2,1,24,3,100,0,0,-1200,192],
[0,2,1,0,6,256,0,0,-1,192],
[0,2,1,0,6,100,0,0,0,192],
[0,2,1,0,0,256,0,0,0,192],
[0,2,1,0,0,100,0,0,0,192],
[0,2,2,8,3,256,0,0,-1360,192],
[0,2,2,8,3,100,0,0,-531,192],
[0,2,2,24,3,256,0,0,-4080,192],
[0,2,2,24,3,100,0,0,-1593,192],
[0,2,2,0,6,256,0,0,-1,192],
[0,2,2,0,6,100,0,0,0,192],
[0,2,2,0,0,256,0,0,0,192],
[0,2,2,0,0,100,0,0,0,192],
[0,2,3,8,3,256,0,0,-1024,192],
[0,2,3,8,3,100,0,0,-400,192],
[0,2,3,24,3,256,0,0,-3072,192],
[0,2,3,24,3,100,0,0,-1200,192],
[0,2,3,0,6,256,0,0,-1,192],
[0,2,3,0,6,100,0,0,0,192],
[0,2,3,0,0,256,0,0,0,192],
[0,2,3,0,0,100,0,0,0,192],
[0,3,0,8,3,256,0,0,-2048,192],
[0,3,0,8,3,100,0,0,-800,192],
[0,3,0,24,3,256,0,0,-6144,192],
[0,3,0,24,3,100,0,0,-2400,192],
[0,3,0,0,6,256,0,0,-3,192],
[0,3,0,0,6,100,0,0,-1,192],
[0,3,0,0,0,256,0,0,0,192],
[0,3,0,0,0,100,0,0,0,192],
[0,3,1,8,3,256,0,0,-2048,192],
[0,3,1,8,3,100,0,0,-800,192],
[0,3,1,24,3,256,0,0,-6144,192],
[0,3,1,24,3,100,0,0,-2400,192],
[0,3,1,0,6,256,0,0,-3,192],
[0,3,1,0,6,100,0,0,-1,192],
[0,3,1,0,0,256,0,0,0,192],
[0,3,1,0,0,100,0,0,0,192],
[0,3,2,8,3,256,0,0,-2048,192],
[0,3,2,8,3,100,0,0,-800,192],
[0,3,2,24,3,256,0,0,-6144,192],
[0,3,2,24,3,100,0,0,-2400,192],
[0,3,2,0,6,256,0,0,-3,192],
[0,3,2,0,6,100,0,0,-1,192],
[0,3,2,0,0,256,0,0,0,192],
[0,3,2,0,0,100,0,0,0,192],
[0,3,3,8,3,256,0,0,-2048,192],
[0,3,3,8,3,100,0,0,-800,192],
[0,3,3,24,3,256,0,0,-6144,192],
[0,3,3,24,3,100,0,0,-2400,192],
[0,3,3,0,6,256,0,0,-3,192],
[0,3,3,0,6,100,0,0,-1,192],
[0,3,3,0,0,256,0,0,0,192],
[0,3,3,0,0,100,0,0,0,192],
[700,0,0,8,3,256,1716,0,1116,64],
[700,0,0,8,3,100,670,0,436,64],
[700,0,0,24,3,256,5150,0,3350,64],
[700,0,0,24,3,100,2011,0,1308,64],
[700,0,0,0,6,256,2,0,1,64],
[700,0,0,0,6,100,0,0,0,64],
[700,0,0,0,0,256,0,0,0,64],
[700,0,0,0,0,100,0,0,0,64],
[700,0,1,8,3,256,429,0,279,64],
[700,0,1,8,3,100,167,0,109,64],
[700,0,1,24,3,256,1287,0,837,64],
[700,0,1,24,3,100,502,0,327,64],
[700,0,1,0,6,256,0,0,0,64],
[700,0,1,0,6,100,0,0,0,64],
[700,0,1,0,0,256,0,0,0,64],
[700,0,1,0,0,100,0,0,0,64],
[700,0,2,8,3,256,0,0,0,64],
[700,0,2,8,3,100,0,0,0,64],
[700,0,2,24,3,256,0,0,0,64],
[700,0,2,24,3,100,0,0,0,64],
[700,0,2,0,6,256,0,0,0,64],
[700,0,2,0,6,100,0,0,0,64],
[700,0,2,0,0,256,0,0,0,64],
[700,0,2,0,0,100,0,0,0,64],
[700,0,3,8,3,256,0,0,0,64],
[700,0,3,8,3,100,0,0,0,64],
[700,0,3,24,3,256,0,0,0,64],
[700,0,3,24,3,100,0,0,0,64],
[700,0,3,0,6,256,0,0,0,64],
[700,0,3,0,6,100,0,0,0,64],
[700,0,3,0,0,256,0,0,0,64],
[700,0,3,0,0,100,0,0,0,64],
[700,1,0,8,3,256,1716,0,1116,128],
[700,1,0,8,3,100,670,0,436,128],
[700,1,0,24,3,256,5150,0,3350,128],
[700,1,0,24,3,100,2011,0,1308,128],
[700,1,0,0,6,256,2,0,1,128],
[700,1,0,0,6,100,0,0,0,128],
[700,1,0,0,0,256,0,0,0,128],
[700,1,0,0,0,100,0,0,0,128],
[700,1,1,8,3,256,571,0,371,128],
[700,1,1,8,3,100,222,0,145,128],
[700,1,1,24,3,256,1716,0,1116,128],
[700,1,1,24,3,100,670,0,436,128],
[700,1,1,0,6,256,0,0,0,128],
[700,1,1,0,6,100,0,0,0,128],
[700,1,1,0,0,256,0,0,0,128],
[700,1,1,0,0,100,0,0,0,128],
[700,1,2,8,3,256,569,0,370,128],
[700,1,2,8,3,100,222,0,144,128],
[700,1,2,24,3,256,1709,0,1112,128],
[700,1,2,24,3,100,667,0,434,128],
[700,1,2,0,6,256,0,0,0,128],
[700,1,2,0,6,100,0,0,0,128],
[700,1,2,0,0,256,0,0,0,128],
[700,1,2,0,0,100,0,0,0,128],
[700,1,3,8,3,256,0,0,0,128],
[700,1,3,8,3,100,0,0,0,128],
[700,1,3,24,3,256,0,0,0,128],
[700,1,3,24,3,100,0,0,0,128],
[700,1,3,0,6,256,0,0,0,128],
[700,1,3,0,6,100,0,0,0,128],
[700,1,3,0,0,256,0,0,0,128],
[700,1,3,0,0,100,0,0,0,128],
[700,2,0,8,3,256,1716,0,1116,192],
[700,2,0,8,3,100,670,0,436,192],
[700,2,0,24,3,256,5150,0,3350,192],
[700,2,0,24,3,100,2011,0,1308,192],
[700,2,0,0,6,256,2,0,1,192],
[700,2,0,0,6,100,0,0,0,192],
[700,2,0,0,0,256,0,0,0,192],
[700,2,0,0,0,100,0,0,0,192],
[700,2,1,8,3,256,858,0,558,192],
[700,2,1,8,3,100,335,0,218,192],
[700,2,1,24,3,256,2575,0,1675,192],
[700,2,1,24,3,100,1005,0,654,192],
[700,2,1,0,6,256,0,0,0,192],
[700,2,1,0,6,100,0,0,0,192],
[700,2,1,0,0,256,0,0,0,192],
[700,2,1,0,0,100,0,0,0,192],
[700,2,2,8,3,256,1139,0,741,192],
[700,2,2,8,3,100,445,0,289,192],
[700,2,2,24,3,256,3419,0,2224,192],
[700,2,2,24,3,100,1335,0,868,192],
[700,2,2,0,6,256,0,0,0,192],
[700,2,2,0,6,100,0,0,0,192],
[700,2,2,0,0,256,0,0,0,192],
[700,2,2,0,0,100,0,0,0,192],
[700,2,3,8,3,256,858,0,558,192],
[700,2,3,8,3,100,335,0,218,192],
[700,2,3,24,3,256,2575,0,1675,192],
[700,2,3,24,3,100,1005,0,654,192],
[700,2,3,0,6,256,0,0,0,192],
[700,2,3,0,6,100,0,0,0,192],
[700,2,3,0,0,256,0,0,0,192],
[700,2,3,0,0,100,0,0,0,192],
[700,3,0,8,3,256,1716,0,1116,192],
[700,3,0,8,3,100,670,0,436,192],
[700,3,0,24,3,256,5150,0,3350,192],
[700,3,0,24,3,100,2011,0,1308,192],
[700,3,0,0,6,256,2,0,1,192],
[700,3,0,0,6,100,0,0,0,192],
[700,3,0,0,0,256,0,0,0,192],
[700,3,0,0,0,100,0,0,0,192],
[700,3,1,8,3,256,1716,0,1116,192],
[700,3,1,8,3,100,670,0,436,192],
[700,3,1,24,3,256,5150,0,3350,192],
[700,3,1,24,3,100,2011,0,1308,192],
[700,3,1,0,6,256,2,0,1,192],
[700,3,1,0,6,100,0,0,0,192],
[700,3,1,0,0,256,0,0,0,192],
[700,3,1,0,0,100,0,0,0,192],
[700,3,2,8,3,256,1716,0,1116,192],
[700,3,2,8,3,100,670,0,436,192],
[700,3,2,24,3,256,5150,0,3350,192],
[700,3,2,24,3,100,2011,0,1308,192],
[700,3,2,0,6,256,2,0,1,192],
[700,3,2,0,6,100,0,0,0,192],
[700,3,2,0,0,256,0,0,0,192],
[700,3,2,0,0,100,0,0,0,192],
[700,3,3,8,3,256,1716,0,1116,192],
[700,3,3,8,3,100,670,0,436,192],
[700,3,3,24,3,256,5150,0,3350,192],
[700,3,3,24,3,100,2011,0,1308,192],
[700,3,3,0,6,256,2,0,1,192],
[700,3,3,0,6,100,0,0,0,192],
[700,3,3,0,0,256,0,0,0,192],
[700,3,3,0,0,100,0,0,0,192],
[1500,0,0,8,3,256,-2035,0,225,64],
[1500,0,0,8,3,100,-795,0,88,64],
[1500,0,0,24,3,256,-6106,0,677,64],
[1500,0,0,24,3,100,-2385,0,264,64],
[1500,0,0,0,6,256,-2,0,0,64],
[1500,0,0,0,6,100,0,0,0,64],
[1500,0,0,0,0,256,0,0,0,64],
[1500,0,0,0,0,100,0,0,0,64],
[1500,0,1,8,3,256,-508,0,56,64],
[1500,0,1,8,3,100,-198,0,22,64],
[1500,0,1,24,3,256,-1526,0,169,64],
[1500,0,1,24,3,100,-596,0,66,64],
[1500,0,1,0,6,256,0,0,0,64],
[1500,0,1,0,6,100,0,0,0,64],
[1500,0,1,0,0,256,0,0,0,64],
[1500,0,1,0,0,100,0,0,0,64],
[1500,0,2,8,3,256,0,0,0,64],
[1500,0,2,8,3,100,0,0,0,64],
[1500,0,2,24,3,256,0,0,0,64],
[1500,0,2,24,3,100,0,0,0,64],
[1500,0,2,0,6,256,0,0,0,64],
[1500,0,2,0,6,100,0,0,0,64],
[1500,0,2,0,0,256,0,0,0,64],
[1500,0,2,0,0,100,0,0,0,64],
[1500,0,3,8,3,256,0,0,0,64],
[1500,0,3,8,3,100,0,0,0,64],
[1500,0,3,24,3,256,0,0,0,64],
[1500,0,3,24,3,100,0,0,0,64],
[1500,0,3,0,6,256,0,0,0,64],
[1500,0,3,0,6,100,0,0,0,64],
[1500,0,3,0,0,256,0,0,0,64],
[1500,0,3,0,0,100,0,0,0,64],
[1500,1,0,8,3,256,-2035,0,225,128],
[1500,1,0,8,3,100,-795,0,88,128],
[1500,1,0,24,3,256,-6106,0,677,128],
[1500,1,0,24,3,100,-2385,0,264,128],
[1500,1,0,0,6,256,-2,0,0,128],
[1500,1,0,0,6,100,0,0,0,128],
[1500,1,0,0,0,256,0,0,0,128],
[1500,1,0,0,0,100,0,0,0,128],
[1500,1,1,8,3,256,-677,0,75,128],
[1500,1,1,8,3,100,-264,0,29,128],
[1500,1,1,24,3,256,-2035,0,225,128],
[1500,1,1,24,3,100,-795,0,88,128],
[1500,1,1,0,6,256,0,0,0,128],
[1500,1,1,0,6,100,0,0,0,128],
[1500,1,1,0,0,256,0,0,0,128],
[1500,1,1,0,0,100,0,0,0,128],
[1500,1,2,8,3,256,-675,0,74,128],
[1500,1,2,8,3,100,-263,0,29,128],
[1500,1,2,24,3,256,-2027,0,224,128],
[1500,1,2,24,3,100,-791,0,87,128],
[1500,1,2,0,6,256,0,0,0,128],
[1500,1,2,0,6,100,0,0,0,128],
[1500,1,2,0,0,256,0,0,0,128],
[1500,1,2,0,0,100,0,0,0,128],
[1500,1,3,8,3,256,0,0,0,128],
[1500,1,3,8,3,100,0,0,0,128],
[1500,1,3,24,3,256,0,0,0,128],
[1500,1,3,24,3,100,0,0,0,128],
[1500,1,3,0,6,256,0,0,0,128],
[1500,1,3,0,6,100,0,0,0,128],
[1500,1,3,0,0,256,0,0,0,128],
[1500,1,3,0,0,100,0,0,0,128],
[1500,2,0,8,3,256,-2035,0,225,192],
[1500,2,0,8,3,100,-795,0,88,192],
[1500,2,0,24,3,256,-6106,0,677,192],
[1500,2,0,24,3,100,-2385,0,264,192],
[1500,2,0,0,6,256,-2,0,0,192],
[1500,2,0,0,6,100,0,0,0,192],
[1500,2,0,0,0,256,0,0,0,192],
[1500,2,0,0,0,100,0,0,0,192],
[1500,2,1,8,3,256,-1017,0,112,192],
[1500,2,1,8,3,100,-397,0,44,192],
[1500,2,1,24,3,256,-3053,0,338,192],
[1500,2,1,24,3,100,-1192,0,132,192],
[1500,2,1,0,6,256,0,0,0,192],
[1500,2,1,0,6,100,0,0,0,192],
[1500,2,1,0,0,256,0,0,0,192],
[1500,2,1,0,0,100,0,0,0,192],
[1500,2,2,8,3,256,-1351,0,149,192],
[1500,2,2,8,3,100,-527,0,58,192],
[1500,2,2,24,3,256,-4055,0,449,192],
[1500,2,2,24,3,100,-1583,0,175,192],
[1500,2,2,0,6,256,0,0,0,192],
[1500,2,2,0,6,100,0,0,0,192],
[1500,2,2,0,0,256,0,0,0,192],
[1500,2,2,0,0,100,0,0,0,192],
[1500,2,3,8,3,256,-1017,0,112,192],
[1500,2,3,8,3,100,-397,0,44,192],
[1500,2,3,24,3,256,-3053,0,338,192],
[1500,2,3,24,3,100,-1192,0,132,192],
[1500,2,3,0,6,256,0,0,0,192],
[1500,2,3,0,6,100,0,0,0,192],
[1500,2,3,0,0,256,0,0,0,192],
[1500,2,3,0,0,100,0,0,0,192],
[1500,3,0,8,3,256,-2035,0,225,192],
[1500,3,0,8,3,100,-795,0,88,192],
[1500,3,0,24,3,256,-6106,0,677,192],
[1500,3,0,24,3,100,-2385,0,264,192],
[1500,3,0,0,6,256,-2,0,0,192],
[1500,3,0,0,6,100,0,0,0,192],
[1500,3,0,0,0,256,0,0,0,192],
[1500,3,0,0,0,100,0,0,0,192],
[1500,3,1,8,3,256,-2035,0,225,192],
[1500,3,1,8,3,100,-795,0,88,192],
[1500,3,1,24,3,256,-6106,0,677,192],
[1500,3,1,24,3,100,-2385,0,264,192],
[1500,3,1,0,6,256,-2,0,0,192],
[1500,3,1,0,6,100,0,0,0,192],
[1500,3,1,0,0,256,0,0,0,192],
[1500,3,1,0,0,100,0,0,0,192],
[1500,3,2,8,3,256,-2035,0,225,192],
[1500,3,2,8,3,100,-795,0,88,192],
[1500,3,2,24,3,256,-6106,0,677,192],
[1500,3,2,24,3,100,-2385,0,264,192],
[1500,3,2,0,6,256,-2,0,0,192],
[1500,3,2,0,6,100,0,0,0,192],
[1500,3,2,0,0,256,0,0,0,192],
[1500,3,2,0,0,100,0,0,0,192],
[1500,3,3,8,3,256,-2035,0,225,192],
[1500,3,3,8,3,100,-795,0,88,192],
[1500,3,3,24,3,256,-6106,0,677,192],
[1500,3,3,24,3,100,-2385,0,264,192],
[1500,3,3,0,6,256,-2,0,0,192],
[1500,3,3,0,6,100,0,0,0,192],
[1500,3,3,0,0,256,0,0,0,192],
[1500,3,3,0,0,100,0,0,0,192]
]"#,
    )
    .unwrap();
    let data = Animations {
        version: 2,
        world: 0,
        metadata: json!({"actors":[{"script_name":"ACTOR", "animation_groups":[
            {"group_index":22,"anim_id":1,"anim_type":0,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]}
        ]}]}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let run = |heading: i64,
               counter: i64,
               scale: i64,
               state: BackwardState,
               admission: LocomotionAdmission| {
        let mut animation =
            ActorAnimation::from_asset(&data, "ACTOR", AnimationGroup::WALK_BACKWARD).unwrap();
        let mut task = Task::WalkBackward;
        let mut position = [0; 3];
        let mut angles = [0, heading as i32, 0];
        let mut counters = (counter as u8) << 6;
        let mut direction = MotionDirection::NONE;
        let mut classification = MotionDirection::NONE;
        let mut called = 0;
        let mut frame = None;
        let mut updates = crate::script::map_updates::MapUpdates::default();
        let done = task
            .complete(
                &[Argument::Integer(1)],
                Invocation {
                    elapsed: Some(0),
                    unpaused_tasks: 0,
                    unpaused_blocking_tasks: 0,
                },
                &mut Some(AnimationCall {
                    animation: &mut animation,
                    ticks: 1,
                    frame: &mut frame,
                    sounds: None,
                }),
                &mut Some(SpatialCall {
                    tick: None,
                    position: &mut position,
                    angles: &mut angles,
                    frame_scale: scale as u32,
                    turn: 0,
                    nominal_ticks: 1,
                    matrix: Matrix::IDENTITY,
                    slave: false,
                    locations: &[],
                    markers: None,
                    effective_position: None,
                    player_position: None,
                    actor_index: 0,
                    map_updates: &mut updates,
                }),
                NativeServices {
                    locomotion: Some(LocomotionCall {
                        state: Ok(state),
                        admission,
                        animation_system: false,
                        motion: Some(MotionCall {
                            classification: &mut classification,
                            direction: &mut direction,
                            counters: &mut counters,
                        }),
                        called: &mut called,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        (done, position, counters, direction, called)
    };
    let admitted = || LocomotionAdmission {
        backward_step_clear: Some(true),
        walk_backward_mode: true,
        ..Default::default()
    };
    for [heading, counter, mode, step, attr9, scale, x, y, z, byte] in rows {
        let state = BackwardState {
            step_adjustment: mode as u8,
            walk_backward_step_attribute: step as u8,
            step_attribute: attr9 as u8,
            ..Default::default()
        };
        let (done, position, counters, direction, called) =
            run(heading, counter, scale, state, admitted());
        let label = format!(
            "heading {heading} counter {counter} mode {mode} step {step} attr9 {attr9} scale {scale}"
        );
        assert!(done, "{label}");
        assert_eq!(position, [x as i32, y as i32, z as i32], "{label}");
        assert_eq!(counters, byte as u8, "{label}");
        assert_eq!(
            (direction, called),
            (MotionDirection::WALK_BACKWARD, 8),
            "{label}"
        );
    }
    // Refusals leave the receiver untouched: lifecycle byte 15 and a blocked step check.
    for (state, admission) in [
        (
            BackwardState {
                living_state: LivingState::HANGING,
                walk_backward_step_attribute: 8,
                ..Default::default()
            },
            admitted(),
        ),
        (
            BackwardState {
                walk_backward_step_attribute: 8,
                ..Default::default()
            },
            LocomotionAdmission {
                backward_step_clear: Some(false),
                ..admitted()
            },
        ),
    ] {
        let (done, position, counters, direction, called) = run(0, 0, 256, state, admission);
        assert_eq!(
            (done, position, counters, direction, called),
            (true, [0; 3], 0, MotionDirection::NONE, 0)
        );
    }
}

#[test]
fn walk_forward_native_snapshot_preserves_variant_and_rebinds_the_task_token() {
    let vm = contract_vm(Native::WalkForward, CallKind::Task, &[4]);
    let restored = NativeTasks::from_snapshot(
        one(Task::WalkForward),
        &vm,
        &BTreeMap::from([(1, 9)]),
        NativeTaskBindings::default(),
    )
    .unwrap();
    assert!(matches!(
        restored.locomotion_operation(9),
        Some(crate::script::tasks::LocomotionOperation::WalkForward)
    ));
    assert!(restored.locomotion_operation(1).is_none());
    assert!(
        NativeTasks::from_snapshot(
            one(Task::WalkForward),
            &contract_vm(Native::MoveForward, CallKind::Task, &[4]),
            &BTreeMap::from([(1, 9)]),
            NativeTaskBindings::default()
        )
        .is_err()
    );
}

#[test]
fn walk_forward_rechecks_step_admission_after_the_startup_counter_saturates() {
    use crate::script::tasks::{LocomotionAdmission, LocomotionCall, MotionCall};
    let mut counters = 48;
    let mut direction = MotionDirection::NONE;
    let mut classification = MotionDirection::NONE;
    let mut called = 0;
    assert!(
        Task::WalkForward
            .complete(
                &[Argument::Integer(4)],
                Invocation {
                    elapsed: Some(0),
                    unpaused_tasks: 0,
                    unpaused_blocking_tasks: 0,
                },
                &mut None,
                &mut None,
                NativeServices {
                    locomotion: Some(LocomotionCall {
                        state: Ok(Default::default()),
                        admission: LocomotionAdmission {
                            forward_step_clear: Some(false),
                            walk_forward_mode: true,
                            forward_admitted: Some(true),
                            ..Default::default()
                        },
                        animation_system: false,
                        motion: Some(MotionCall {
                            classification: &mut classification,
                            direction: &mut direction,
                            counters: &mut counters
                        }),
                        called: &mut called,
                    }),
                    ..Default::default()
                }
            )
            .unwrap()
    );
    assert_eq!(
        (direction, counters, called),
        (MotionDirection::NONE, 48, 0)
    );
    assert_eq!(classification, MotionDirection::NONE);
}

#[test]
fn deep_water_forward_needs_the_edge_probe_and_a_failing_probe_completes_the_call() {
    use crate::script::tasks::{LocomotionAdmission, LocomotionCall, MotionCall};
    for (probe, expected) in [(Some(false), Some(true)), (None, None)] {
        let mut counters = 48;
        let mut direction = MotionDirection::NONE;
        let mut classification = MotionDirection::NONE;
        let mut called = 0;
        let result = Task::Forward.complete(
            &[Argument::Integer(4)],
            Invocation {
                elapsed: Some(0),
                unpaused_tasks: 0,
                unpaused_blocking_tasks: 0,
            },
            &mut None,
            &mut None,
            NativeServices {
                locomotion: Some(LocomotionCall {
                    state: Ok(crate::script::locomotion::BackwardState {
                        surface: Surface::DEEPWATER,
                        ..Default::default()
                    }),
                    admission: LocomotionAdmission {
                        edge_probe_clear: probe,
                        forward_admitted: Some(true),
                        ..Default::default()
                    },
                    animation_system: false,
                    motion: Some(MotionCall {
                        classification: &mut classification,
                        direction: &mut direction,
                        counters: &mut counters,
                    }),
                    called: &mut called,
                }),
                ..Default::default()
            },
        );
        match expected {
            Some(done) => assert_eq!(result.unwrap(), done),
            None => assert!(
                format!("{:#}", result.unwrap_err()).contains("edge probe input unavailable")
            ),
        }
        assert_eq!((direction, called), (MotionDirection::FORWARD, 0));
        assert_eq!(classification, MotionDirection::FORWARD);
    }
}

#[test]
fn synchronous_movement_ignores_task_identity_and_script_calls_keep_their_slots() {
    use crate::script::tasks::{LocomotionAdmission, LocomotionCall};
    let mut called = 0;
    let mut tasks = NativeTasks {
        next: u64::MAX,
        ..Default::default()
    };
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let refused = || crate::script::locomotion::BackwardState {
        rope_attached: true,
        ..Default::default()
    };
    assert!(matches!(
        tasks
            .call_synchronous_movement(
                super::super::super::LocomotionOperation::Forward,
                &[Argument::Integer(1)],
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    locomotion: Some(LocomotionCall {
                        state: Ok(refused()),
                        admission: LocomotionAdmission::default(),
                        animation_system: true,
                        motion: None,
                        called: &mut called
                    }),
                    ..Default::default()
                }
            )
            .unwrap(),
        Some(CallResult::Complete(0))
    ));
    assert_eq!(tasks.next, u64::MAX);
    assert!(tasks.tasks.is_empty());
    assert_eq!(called, 0);
    let error = tasks
        .call(
            (Native::MoveForward, CallKind::Function),
            &[Argument::Integer(1)],
            invocation,
            &mut None,
            &mut None,
            NativeServices::default(),
        )
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("function-encoded MoveForward timing unsupported")
    );
    let error = tasks
        .call(
            (Native::MoveForward, CallKind::Task),
            &[Argument::Integer(1)],
            invocation,
            &mut None,
            &mut None,
            NativeServices::default(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("identity exhausted"));
    assert_eq!(tasks.next, u64::MAX);
    assert!(tasks.tasks.is_empty());

    let mut tasks = NativeTasks::default();
    assert!(matches!(
        tasks
            .call(
                (Native::MoveForward, CallKind::Task),
                &[Argument::Integer(1)],
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    locomotion: Some(LocomotionCall {
                        state: Ok(refused()),
                        admission: LocomotionAdmission::default(),
                        animation_system: true,
                        motion: None,
                        called: &mut called
                    }),
                    ..Default::default()
                }
            )
            .unwrap(),
        Some(CallResult::Pending(1))
    ));
    assert_eq!(tasks.next, 1);
    assert_eq!(tasks.tasks.len(), 1);
    assert!(matches!(
        tasks
            .call_synchronous_movement(
                super::super::super::LocomotionOperation::Forward,
                &[Argument::Integer(1)],
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    locomotion: Some(LocomotionCall {
                        state: Ok(refused()),
                        admission: LocomotionAdmission::default(),
                        animation_system: true,
                        motion: None,
                        called: &mut called
                    }),
                    ..Default::default()
                }
            )
            .unwrap(),
        Some(CallResult::Complete(0))
    ));
    assert_eq!(tasks.next, 1);
    assert_eq!(tasks.tasks.len(), 1);
}
