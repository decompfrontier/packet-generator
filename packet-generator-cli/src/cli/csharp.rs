use bpaf::Bpaf;

/// Which serialization library to use for C++.
#[derive(Debug, Clone, Bpaf)]
pub enum CSharpSerializer {
    /// Serialize in JSON with `System.Text.Json`.
    SystemTextJson,
}

#[derive(Debug, Clone, Bpaf)]
#[bpaf(adjacent)]
pub struct CSharpOptions {
    csharp: (),

    #[bpaf(external(c_sharp_serializer))]
    pub serializer: CSharpSerializer,

    /// Specifies the namespace for the project.
    #[bpaf(long("namespace"), argument("Foo.Bar"))]
    namespace: String,
}
