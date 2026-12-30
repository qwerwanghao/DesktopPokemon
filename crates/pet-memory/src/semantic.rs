//! [Future] A subsequent plugin migration may add memory_embeddings keyed by
//! memory_id with model_id, dims, vector_blob and updated_at_ms (docs/02 §2.1).
pub trait SemanticRetriever: Send + Sync {
    fn model_id(&self) -> &str;
    fn search(&self, query: &str, limit: usize) -> Result<Vec<(String, f32)>, pet_core::AppError>;
}
