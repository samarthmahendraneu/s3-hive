pub mod crypto;
pub mod dedup;
pub mod device;
pub mod durability;
pub mod erasure;
pub mod error;
pub mod lrc;
pub mod placement;
pub mod policy;
pub mod qr;
pub mod redundancy;
pub mod security;
pub mod torrent;
pub mod types;

pub use crypto::{PeerAuthKey, PersonalVaultKey, UserIdentityLink};
pub use dedup::{CompressionCodec, DedupPlan, FastCdcConfig};
pub use device::{DeviceClass, DeviceProfile, StorageRole};
pub use lrc::LrcProfile;
pub use policy::{
    BucketPolicy, PolicyDecision, PolicyEffect, PolicyEvalContext, PolicyStatement, PolicyTemplate,
    PolicyTemplateDescriptor, PrincipalSpec, StringOrVec,
};
pub use qr::QrMatrix;
pub use redundancy::{HybridDecision, ObjectClass, RedundancyStrategy};
pub use security::{
    CapabilityAction, CriticalOpKind, CriticalOpProposal, DeviceCapability, NodeSigningKey,
    PorChallenge, PorResponse, QuorumConsensusLog, ReplayAuthHeader, ReplayGuard, ShamirShare,
    SignedManifest,
};
pub use error::{Result, S3FlyError};
pub use torrent::{
    assemble_metadata_torrent, build_metadata_torrent, rarest_first_pieces, slugify_bucket,
    GroupDevice, GroupId, GroupMagnet, MetadataTorrent, SwarmGroup, METADATA_PIECE_SIZE,
};
pub use types::*;
