use super::LanguageAdapter;
use std::path::Path;

#[derive(Debug)]
pub struct Java;
impl LanguageAdapter for Java {
    fn name(&self) -> &'static str {
        "java"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["java"]
    }
    fn project_check(&self, root: &Path) -> Option<String> {
        if root.join("mvnw").is_file() {
            Some("./mvnw -q test".into())
        } else if root.join("pom.xml").is_file() {
            Some("mvn -q test".into())
        } else if root.join("gradlew").is_file() {
            Some("./gradlew test".into())
        } else {
            None
        }
    }
}
