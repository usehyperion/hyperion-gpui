#[derive(Debug, Clone, PartialEq)]
pub struct Cheermote {
    pub prefix: String,
    pub tiers: Vec<CheermoteTier>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheermoteTier {
    /// The fewest bits a cheer needs to reach this tier.
    pub bits: u64,
    pub color: String,
}
