use thiserror::Error;

/// Unified error type for S3-Fly, mapping cleanly to AWS S3 XML error codes and HTTP status codes.
#[derive(Debug, Error)]
pub enum S3FlyError {
    #[error("The specified bucket does not exist: {0}")]
    NoSuchBucket(String),

    #[error("The specified bucket already exists: {0}")]
    BucketAlreadyOwnedByYou(String),

    #[error("The bucket you tried to delete is not empty: {0}")]
    BucketNotEmpty(String),

    #[error("Invalid bucket name: {0}")]
    InvalidBucketName(String),

    #[error("The specified key does not exist: {0}")]
    NoSuchKey(String),

    #[error("The specified version does not exist: {0}")]
    NoSuchVersion(String),

    #[error("The specified multipart upload does not exist: {0}")]
    NoSuchUpload(String),

    #[error("Invalid multipart part: {0}")]
    InvalidPart(String),

    #[error("The requested range is not satisfiable: {0}")]
    InvalidRange(String),

    #[error("At least one of the pre-conditions you specified did not hold: {0}")]
    PreconditionFailed(String),

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Malformed bucket policy: {0}")]
    MalformedPolicy(String),

    #[error("The bucket policy does not exist: {0}")]
    NoSuchBucketPolicy(String),

    #[error("Access denied: {0}")]
    AccessDenied(String),

    #[error("Signature does not match: {0}")]
    SignatureDoesNotMatch(String),

    #[error("Please reduce your request rate (immune defense active): {0}")]
    SlowDown(String),

    #[error("Erasure coding error: {0}")]
    Erasure(String),

    #[error("Cryptographic or integrity error: {0}")]
    Crypto(String),

    #[error("Shard integrity failed (bit-rot or Byzantine peer): {0}")]
    DataCorrupted(String),

    #[error("Insufficient healthy shards to satisfy quorum: {0}")]
    QuorumUnavailable(String),

    #[error("Node storage quota exceeded: {0}")]
    InsufficientStorage(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serialization(String),

    #[error("Internal organism error: {0}")]
    Internal(String),
}

impl S3FlyError {
    /// Official AWS S3 XML `<Code>` string.
    pub fn s3_code(&self) -> &'static str {
        match self {
            Self::NoSuchBucket(_) => "NoSuchBucket",
            Self::BucketAlreadyOwnedByYou(_) => "BucketAlreadyOwnedByYou",
            Self::BucketNotEmpty(_) => "BucketNotEmpty",
            Self::InvalidBucketName(_) => "InvalidBucketName",
            Self::NoSuchKey(_) => "NoSuchKey",
            Self::NoSuchVersion(_) => "NoSuchVersion",
            Self::NoSuchUpload(_) => "NoSuchUpload",
            Self::InvalidPart(_) => "InvalidPart",
            Self::InvalidRange(_) => "InvalidRange",
            Self::PreconditionFailed(_) => "PreconditionFailed",
            Self::InvalidArgument(_) => "InvalidArgument",
            Self::MalformedPolicy(_) => "MalformedPolicy",
            Self::NoSuchBucketPolicy(_) => "NoSuchBucketPolicy",
            Self::AccessDenied(_) => "AccessDenied",
            Self::SignatureDoesNotMatch(_) => "SignatureDoesNotMatch",
            Self::SlowDown(_) => "SlowDown",
            Self::Erasure(_) => "InternalError",
            Self::Crypto(_) => "InternalError",
            Self::DataCorrupted(_) => "InternalError",
            Self::QuorumUnavailable(_) => "ServiceUnavailable",
            Self::InsufficientStorage(_) => "QuotaExceeded",
            Self::Io(_) => "InternalError",
            Self::Serialization(_) => "MalformedXML",
            Self::Internal(_) => "InternalError",
        }
    }

    /// Standard HTTP status code corresponding to the S3 error.
    pub fn status_code(&self) -> u16 {
        match self {
            Self::NoSuchBucket(_)
            | Self::NoSuchKey(_)
            | Self::NoSuchVersion(_)
            | Self::NoSuchUpload(_)
            | Self::NoSuchBucketPolicy(_) => 404,
            Self::BucketAlreadyOwnedByYou(_) | Self::BucketNotEmpty(_) => 409,
            Self::InvalidBucketName(_)
            | Self::InvalidPart(_)
            | Self::InvalidArgument(_)
            | Self::MalformedPolicy(_)
            | Self::Serialization(_) => 400,
            Self::InvalidRange(_) => 416,
            Self::PreconditionFailed(_) => 412,
            Self::AccessDenied(_) | Self::SignatureDoesNotMatch(_) => 403,
            Self::SlowDown(_) => 429,
            Self::QuorumUnavailable(_) => 503,
            Self::InsufficientStorage(_) => 507,
            Self::Erasure(_)
            | Self::Crypto(_)
            | Self::DataCorrupted(_)
            | Self::Io(_)
            | Self::Internal(_) => 500,
        }
    }
}

pub type Result<T> = std::result::Result<T, S3FlyError>;
