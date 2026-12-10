//! PARTIE 19.2 : le nombre de references multiplie par la longueur d'une chaine du
//! reservoir ne doit pas depasser, de beaucoup, la taille du fichier. Les classes sont
//! construites octet par octet ; les tailles restent petites pour qu'un refus absent ne
//! coute qu'environ cent megaoctets.

use rfx_bytecode::{ClassFile, ParseError};

/// Longueur du nom que les references repetent.
const LONG: usize = 60_000;
/// Nombre de references.
const REPEATS: u16 = 2_000;

/// Reservoir en cours d'ecriture : `entries` constantes, indices a partir de 1.
#[derive(Default)]
struct Pool {
    bytes: Vec<u8>,
    entries: u16,
}

impl Pool {
    fn push(&mut self, tag: u8, body: &[u8]) -> u16 {
        self.bytes.push(tag);
        self.bytes.extend_from_slice(body);
        self.entries += 1;
        self.entries
    }

    fn utf8(&mut self, text: &str) -> u16 {
        let mut body = u16::try_from(text.len()).unwrap().to_be_bytes().to_vec();
        body.extend_from_slice(text.as_bytes());
        self.push(1, &body)
    }

    fn class(&mut self, name: u16) -> u16 {
        self.push(7, &name.to_be_bytes())
    }

    fn pair(&mut self, tag: u8, first: u16, second: u16) -> u16 {
        let mut body = first.to_be_bytes().to_vec();
        body.extend_from_slice(&second.to_be_bytes());
        self.push(tag, &body)
    }
}

fn attribute(name: u16, body: &[u8]) -> Vec<u8> {
    let mut out = name.to_be_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn u16s(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// Classe `c/C` : interfaces, au plus une methode statique `m()V`, et des attributs.
fn class(
    mut pool: Pool,
    interfaces: &[u16],
    code: Option<&[u8]>,
    attributes: &[Vec<u8>],
) -> Vec<u8> {
    let this_name = pool.utf8("c/C");
    let this = pool.class(this_name);
    let (method_name, descriptor, code_name) =
        (pool.utf8("m"), pool.utf8("()V"), pool.utf8("Code"));
    let mut out = 0xCAFE_BABE_u32.to_be_bytes().to_vec();
    out.extend(u16s(&[0, 61, pool.entries + 1]));
    out.extend_from_slice(&pool.bytes);
    out.extend(u16s(&[0x21, this, 0]));
    out.extend(u16s(&[u16::try_from(interfaces.len()).unwrap()]));
    out.extend(u16s(interfaces));
    out.extend(u16s(&[0, u16::from(code.is_some())]));
    if let Some(code) = code {
        out.extend(u16s(&[0x0008, method_name, descriptor, 1]));
        let mut body = u16s(&[4, 4]);
        body.extend_from_slice(&u32::try_from(code.len()).unwrap().to_be_bytes());
        body.extend_from_slice(code);
        body.extend(u16s(&[0, 0]));
        out.extend(attribute(code_name, &body));
    }
    out.extend(u16s(&[u16::try_from(attributes.len()).unwrap()]));
    for a in attributes {
        out.extend_from_slice(a);
    }
    out
}

fn long_name() -> String {
    "a".repeat(LONG)
}

fn refused(bytes: &[u8]) -> bool {
    matches!(ClassFile::parse(bytes), Err(ParseError::Malformed(_)))
}

#[test]
fn one_annotation_type_repeated_is_bounded() {
    let mut pool = Pool::default();
    let long = pool.utf8(&long_name());
    let name = pool.utf8("RuntimeInvisibleAnnotations");
    let mut body = u16s(&[REPEATS]);
    for _ in 0..REPEATS {
        body.extend(u16s(&[long, 0]));
    }
    assert!(refused(&class(pool, &[], None, &[attribute(name, &body)])));
}

#[test]
fn one_interface_repeated_is_bounded() {
    let mut pool = Pool::default();
    let long = pool.utf8(&long_name());
    let interface = pool.class(long);
    let interfaces = vec![interface; usize::from(REPEATS)];
    assert!(refused(&class(pool, &interfaces, None, &[])));
}

/// Code : `REPEATS` fois l'instruction `opcode index`, puis `return`.
fn repeated(opcode: u8, index: u16) -> Vec<u8> {
    let mut code = Vec::new();
    for _ in 0..REPEATS {
        code.push(opcode);
        code.extend_from_slice(&index.to_be_bytes());
    }
    code.push(0xb1);
    code
}

fn long_method_ref(pool: &mut Pool) -> u16 {
    let long = pool.utf8(&long_name());
    let owner = pool.class(long);
    let descriptor = pool.utf8("()V");
    let name_and_type = pool.pair(12, long, descriptor);
    pool.pair(10, owner, name_and_type)
}

#[test]
fn calls_to_one_long_member_are_bounded() {
    let mut pool = Pool::default();
    let member = long_method_ref(&mut pool);
    assert!(refused(&class(
        pool,
        &[],
        Some(&repeated(0xb8, member)),
        &[]
    )));
}

#[test]
fn allocations_of_one_long_class_are_bounded() {
    let mut pool = Pool::default();
    let long = pool.utf8(&long_name());
    let target = pool.class(long);
    assert!(refused(&class(
        pool,
        &[],
        Some(&repeated(0xbb, target)),
        &[]
    )));
}

/// Un seul site, mais une amorce dont chaque argument statique designe le meme handle.
#[test]
fn repeated_bootstrap_handles_are_bounded() {
    let mut pool = Pool::default();
    let member = long_method_ref(&mut pool);
    let handle = pool.push(15, &[6, member.to_be_bytes()[0], member.to_be_bytes()[1]]);
    let (name, descriptor) = (pool.utf8("run"), pool.utf8("()V"));
    let name_and_type = pool.pair(12, name, descriptor);
    let site = pool.pair(18, 0, name_and_type);
    let table = pool.utf8("BootstrapMethods");
    let mut body = u16s(&[1, handle, REPEATS]);
    body.extend(u16s(&vec![handle; usize::from(REPEATS)]));
    let [high, low] = site.to_be_bytes();
    let code = [0xba, high, low, 0, 0, 0xb1];
    assert!(refused(&class(
        pool,
        &[],
        Some(&code),
        &[attribute(table, &body)]
    )));
}

/// Temoin : les memes formes, repetees peu de fois, se lisent.
#[test]
fn a_few_references_to_a_long_name_are_read() {
    let mut pool = Pool::default();
    let member = long_method_ref(&mut pool);
    let [high, low] = member.to_be_bytes();
    let code = [0xb8, high, low, 0xb8, high, low, 0xb1];
    let class = ClassFile::parse(&class(pool, &[], Some(&code), &[])).expect("lisible");
    let method = class.method("m", "()V").expect("methode");
    assert_eq!(class.call_sites(method).expect("sites").len(), 2);
}
