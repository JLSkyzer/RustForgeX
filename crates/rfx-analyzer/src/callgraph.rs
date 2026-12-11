//! C-07 : graphe d'appel partiel d'une unite de travail.
//!
//! Cahier des charges : PARTIE 5.7. Exigences : R-340 (bornes), R-341 (polymorphisme
//! non borne = non resolu, P-02), FM-15. Tests : T-160 a T-164. Decision : ADR-050.
//! Maturite : `STABLE`.
//!
//! # Ce que « resolu » veut dire ici
//!
//! Une arete resolue designe la methode qui s'executera, sans supposition sur des
//! classes absentes. Trois cas :
//!
//! - l'appel est lie statiquement (`invokestatic`, `invokespecial`, methode privee ou
//!   finale, classe finale) : la cible est sure, meme dans une classe hors de l'index
//!   (elle est alors un noeud externe, non explore) ;
//! - l'appel est virtuel, par une **classe**, et les classes concretes connues n'offrent
//!   qu'une a quatre cibles : une arete par cible. Ce resultat vaut pour l'ensemble de classes donne ;
//!   charger une nouvelle sous-classe peut l'invalider, d'ou un graphe a recalculer
//!   quand l'index change (ADR-050) ;
//! - une lambda dont la methode d'implementation est lisible dans le reservoir.
//!
//! Tout le reste — appel par une interface, classe absente, plus de quatre cibles,
//! aucune implementation, reflexion, autre `invokedynamic` — est une arete non
//! resolue, comptee.
//!
//! # Initialisation statique implicite
//!
//! `new`, `getstatic`, `putstatic`, `invokestatic` et les references de methode statique
//! ou de constructeur peuvent executer un `<clinit>` (JVMS §5.5), que le bytecode
//! n'ecrit pas comme un appel. Chaque initialiseur de la classe visee, de ses
//! super-classes et de ses super-interfaces est une arete (`Resolution::Initializer`),
//! sauf pour la classe de la methode et ses super-classes, deja initialisees ou en
//! cours de l'etre. L'etat reel de la JVM n'est pas connu : une classe deja initialisee
//! en jeu est tenue pour initialisable. Une classe illisible donne une arete non resolue.
//!
//! Les appels ecrits sont explores d'abord, les initialiseurs ensuite, et seulement tant
//! qu'ils peuvent changer une conclusion (ADR-114) : des que les effets de l'unite sont
//! deja inconnus, les initialiseurs restants sont laisses de cote. La racine recoit
//! alors une arete [`Unresolved::UnexploredInitializer`] : rien de ce qu'ils font n'est
//! tenu pour absent.
//!
//! # Interfaces ouvertes
//!
//! Une interface peut etre implementee par des classes que l'index ne verra jamais :
//! les classes cachees des lambdas (`LambdaMetafactory`), les `Proxy`, les classes
//! generees a l'execution. Aucune enumeration de ses implementations n'est donc
//! complete, et un appel par une interface n'est jamais declare resolu — sauf vers une
//! methode privee de l'interface, qui ne peut pas etre redefinie (ADR-051).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Instant;

use rfx_bytecode::{
    access, CallSite, CallTarget, Instruction, InvokeKind, MemberRef, MethodHandleRef, Op,
};

use crate::hierarchy::{
    side_conditional, ClassIndex, MethodRef, Selection, OBJECT, OBJECT_METHODS,
};

/// Profondeur d'exploration par defaut (`analysis.max_call_depth`, R-340).
pub const DEFAULT_MAX_CALL_DEPTH: u32 = 12;

/// Noeuds par graphe par defaut (`analysis.max_nodes_per_workload`, R-340).
pub const DEFAULT_MAX_NODES: usize = 2_000;

/// Bytecode demande au plus par site d'appel et par tour (ADR-051).
pub const MAX_REQUESTS_PER_SITE: usize = 8;

/// Cibles au plus d'un appel polymorphe borne ; au-dela, il est non resolu (R-341).
pub const MAX_POLYMORPHIC_TARGETS: usize = 4;

/// Bornes de l'exploration (R-340).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Profondeur au plus, la racine etant a 0.
    pub max_call_depth: u32,
    /// Noeuds au plus.
    pub max_nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
            max_nodes: DEFAULT_MAX_NODES,
        }
    }
}

/// Comment une arete resolue l'a ete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resolution {
    /// `invokestatic`.
    Static,
    /// `invokespecial` : constructeur, `super`, methode privee.
    Special,
    /// Appel virtuel dont la cible ne peut pas etre redefinie : methode privee ou
    /// finale, classe finale.
    Exact,
    /// Une seule cible parmi les classes chargees.
    Monomorphic,
    /// Deux a quatre cibles parmi les classes chargees.
    Polymorphic,
    /// Methode d'implementation d'une lambda ou d'une reference de methode.
    Lambda,
    /// Initialiseur statique qu'une instruction peut declencher (JVMS §5.5).
    Initializer,
}

/// Pourquoi un appel n'est pas resolu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unresolved {
    /// Une classe necessaire a la resolution est absente de l'index (FM-15).
    UnknownClass,
    /// Appel par une interface : des classes invisibles a l'index (lambdas, `Proxy`,
    /// classes generees) peuvent l'implementer (ADR-051).
    OpenInterface,
    /// Appel virtuel sur une classe non finale, methode non finale, alors que des classes
    /// peuvent etre definies a l'execution : une sous-classe invisible a l'index peut la
    /// redefinir (ADR-077).
    OpenClass,
    /// Plus de [`MAX_POLYMORPHIC_TARGETS`] cibles (R-341).
    Megamorphic,
    /// Aucune implementation concrete chargee.
    NoImplementation,
    /// Plusieurs methodes par defaut candidates.
    Ambiguous,
    /// `invokedynamic` qui n'est pas une lambda, ou constante dynamique.
    Dynamic,
    /// Reflexion : `Method.invoke`, `MethodHandle.invoke*`, `newInstance`.
    Reflection,
    /// Code illisible : la methode n'a pas pu etre parcourue.
    Malformed,
    /// Les cibles du site ne tiennent pas toutes sous la borne de noeuds (R-340) :
    /// aucune n'est affirmee, un ensemble partiel serait un faux resolu (ADR-053).
    Truncated,
    /// Une cible porte `@OnlyIn` : le `RuntimeDistCleaner` de Forge la retire de
    /// l'autre cote, et le natif ne sait pas lequel (ADR-059).
    SideConditional,
    /// La methode resolue est de paquet, et la methode trouvee pour un receveur est d'un
    /// autre paquet : elle ne la redefinit peut-etre pas (JVMS §5.4.5, ADR-059).
    PackagePrivate,
    /// Une classe qu'une instruction peut initialiser n'est pas lisible.
    Initializer,
    /// Des initialiseurs que le code peut declencher n'ont pas ete explores, les effets
    /// de l'unite etant deja inconnus (ADR-114). Porte par la racine.
    UnexploredInitializer,
}

/// Attribut d'une arete (PARTIE 5.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    /// Cible sure.
    Resolved(Resolution),
    /// Cible inconnue.
    VirtualUnresolved(Unresolved),
    /// Arete observee a l'execution (contexte d'appel reel).
    DynamicObserved,
}

/// Une arete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// Noeud appelant.
    pub from: usize,
    /// Noeud appele ; absent pour une arete non resolue.
    pub to: Option<usize>,
    /// Methode designee par le site d'appel, telle qu'ecrite ; absente pour un
    /// `invokedynamic` et une arete observee.
    pub reference: Option<MethodRef>,
    /// Position du site d'appel dans le code de l'appelant.
    pub offset: Option<u32>,
    /// Attribut.
    pub kind: EdgeKind,
}

/// Un noeud : une methode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Methode.
    pub method: MethodRef,
    /// Distance a la racine, en appels.
    pub depth: u32,
    /// `true` si sa classe ou son code est absent de l'index : non explore.
    pub external: bool,
    /// `true` si la methode appartient a un cycle d'appels (Tarjan).
    pub recursive: bool,
}

/// Graphe d'appel partiel.
#[derive(Debug, Clone, Default)]
pub struct CallGraph {
    nodes: Vec<Node>,
    by_method: HashMap<MethodRef, usize>,
    edges: Vec<Edge>,
    truncated: bool,
    resolved_calls: u32,
    unresolved_calls: u32,
    reflection: bool,
    initializers_unexplored: bool,
    build_ns: u64,
}

/// Initialiseurs qu'un noeud peut declencher, a explorer apres les appels ecrits.
struct Deferred {
    /// Noeud appelant.
    from: usize,
    /// Initialiseurs.
    targets: Vec<MethodRef>,
    /// Leur profondeur.
    depth: u32,
}

/// Appels reflexifs : proprietaire et nom.
const REFLECTIVE: [(&str, &str); 6] = [
    ("java/lang/reflect/Method", "invoke"),
    ("java/lang/reflect/Constructor", "newInstance"),
    ("java/lang/Class", "newInstance"),
    ("java/lang/invoke/MethodHandle", "invoke"),
    ("java/lang/invoke/MethodHandle", "invokeExact"),
    ("java/lang/invoke/MethodHandle", "invokeWithArguments"),
];

const LAMBDA_FACTORY: &str = "java/lang/invoke/LambdaMetafactory";

/// Methodes de `java/lang/Object` qu'une classe peut redefinir (JDK 17) ; les autres
/// sont finales et suivent la voie des cibles fixes.
const OBJECT_OVERRIDABLE: [(&str, &str); 5] = [
    ("equals", "(Ljava/lang/Object;)Z"),
    ("hashCode", "()I"),
    ("toString", "()Ljava/lang/String;"),
    ("clone", "()Ljava/lang/Object;"),
    ("finalize", "()V"),
];

/// L'index, et les sous-types concrets deja enumeres pendant une construction.
///
/// Enumerer les sous-types d'une classe parcourt tout son sous-arbre ; une meme classe
/// revient sur des milliers de sites. Mesure sur les classes du jeu (ADR-052) : sans
/// memoire, cette enumeration faisait plus de 90 % du temps de construction d'un
/// graphe. L'index ne change pas pendant [`CallGraph::build`] — seules les demandes,
/// qui n'influent pas sur les sous-types — : la reponse memorisee est donc exacte, et
/// la memoire meurt avec la construction.
struct Resolver<'a> {
    classes: &'a ClassIndex,
    subtypes: RefCell<HashMap<String, Option<Rc<[&'a str]>>>>,
}

impl<'a> Resolver<'a> {
    fn new(classes: &'a ClassIndex) -> Self {
        Self {
            classes,
            subtypes: RefCell::new(HashMap::new()),
        }
    }

    /// [`ClassIndex::concrete_subtypes`], une seule fois par classe et par construction.
    fn concrete_subtypes(&self, name: &str) -> Option<Rc<[&'a str]>> {
        if let Some(known) = self.subtypes.borrow().get(name) {
            return known.clone();
        }
        let found: Option<Rc<[&'a str]>> = self.classes.concrete_subtypes(name).map(Rc::from);
        self.subtypes
            .borrow_mut()
            .insert(name.to_owned(), found.clone());
        found
    }
}

impl CallGraph {
    /// Construit le graphe depuis `root`, dans les bornes donnees.
    #[must_use]
    pub fn build(classes: &ClassIndex, root: &MethodRef, limits: Limits) -> Self {
        let started = Instant::now();
        let resolver = Resolver::new(classes);
        let mut graph = Self::default();
        let mut queue = VecDeque::from([graph.add_node(root.clone(), 0)]);
        let mut deferred = VecDeque::new();
        // Les appels ecrits d'abord, en entier.
        while let Some(id) = queue.pop_front() {
            graph.expand(&resolver, id, limits, &mut queue, &mut deferred);
        }
        // Puis les initialiseurs, tant qu'ils peuvent changer une conclusion (ADR-114).
        let mut checked = None;
        while !(queue.is_empty() && deferred.is_empty()) {
            // La question ne se repose que si le graphe a gagne un inconnu.
            let unknowns = (graph.truncated, graph.unresolved_calls);
            if checked != Some(unknowns) {
                if graph.already_unknown(classes) {
                    graph.skip_initializers();
                    break;
                }
                checked = Some(unknowns);
            }
            if let Some(id) = queue.pop_front() {
                graph.expand(&resolver, id, limits, &mut queue, &mut deferred);
            } else if let Some(next) = deferred.pop_front() {
                graph.add_initializers(next.from, next.targets, next.depth, limits, &mut queue);
            }
        }
        graph.mark_recursion();
        graph.build_ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        graph
    }

    /// Explore le code d'un noeud : ses appels ecrits ; les initialisations qu'il peut
    /// declencher sont mises de cote.
    fn expand(
        &mut self,
        resolver: &Resolver<'_>,
        id: usize,
        limits: Limits,
        queue: &mut VecDeque<usize>,
        deferred: &mut VecDeque<Deferred>,
    ) {
        let classes = resolver.classes;
        let node = self.nodes[id].clone();
        let found = classes.class(&node.method.owner).and_then(|class| {
            class
                .method(&node.method.name, &node.method.descriptor)
                .map(|method| (class, method))
        });
        let Some((class, method)) = found else {
            self.nodes[id].external = true;
            return;
        };
        let (Ok(sites), Ok(instructions)) = (class.call_sites(method), class.instructions(method))
        else {
            self.push_unresolved(id, None, None, Unresolved::Malformed);
            return;
        };
        let found = initializers(classes, &node.method.owner, &instructions, &sites);
        if sites.is_empty() && found.is_empty() {
            return;
        }
        if node.depth >= limits.max_call_depth {
            self.truncated = true;
            return;
        }
        for site in sites {
            self.add_site(resolver, id, &site, node.depth + 1, limits, queue);
        }
        // Une classe illisible se constate tout de suite : cela ne coute pas un parcours.
        if found.contains(&None) {
            self.push_unresolved(id, None, None, Unresolved::Initializer);
        }
        let targets: Vec<MethodRef> = found.into_iter().flatten().collect();
        if !targets.is_empty() {
            deferred.push_back(Deferred {
                from: id,
                targets,
                depth: node.depth + 1,
            });
        }
    }

    /// `true` si les effets de l'unite sont deja inconnus, quoi que fassent ses
    /// initialiseurs : une borne a arrete l'exploration, ou un site non resolu pour de
    /// bon est atteint par des aretes qui portent les effets jusqu'a la racine. Ne decide
    /// que de ce qui merite d'etre explore, jamais de ce qui est affirme.
    fn already_unknown(&self, classes: &ClassIndex) -> bool {
        if self.truncated {
            return true;
        }
        let mut successors = vec![Vec::new(); self.nodes.len()];
        for edge in &self.edges {
            // Le corps d'une lambda ne s'execute pas a sa creation (C-11).
            if let (EdgeKind::Resolved(resolution), Some(to)) = (edge.kind, edge.to) {
                if resolution != Resolution::Lambda {
                    successors[edge.from].push(to);
                }
            }
        }
        let mut reached = vec![false; self.nodes.len()];
        let mut stack = vec![0];
        while let Some(id) = stack.pop() {
            if !std::mem::replace(&mut reached[id], true) {
                stack.extend_from_slice(&successors[id]);
            }
        }
        // Une classe demandee peut encore lever ces deux motifs au tour suivant.
        let pending = classes.has_requests();
        self.edges.iter().any(|edge| {
            let EdgeKind::VirtualUnresolved(reason) = edge.kind else {
                return false;
            };
            reached[edge.from]
                && match reason {
                    // Une concatenation de chaines est sans effet pour C-11.
                    Unresolved::Dynamic => false,
                    Unresolved::UnknownClass | Unresolved::Initializer => !pending,
                    _ => true,
                }
        })
    }

    /// Renonce aux initialiseurs restants, et le dit sur la racine.
    fn skip_initializers(&mut self) {
        self.initializers_unexplored = true;
        // Ce qu'il ferait de reflexif n'est pas vu non plus (UNKNOWN = CONSERVATIVE).
        self.reflection = true;
        self.push_unresolved(0, None, None, Unresolved::UnexploredInitializer);
    }

    fn add_node(&mut self, method: MethodRef, depth: u32) -> usize {
        let id = self.nodes.len();
        self.by_method.insert(method.clone(), id);
        self.nodes.push(Node {
            method,
            depth,
            external: false,
            recursive: false,
        });
        id
    }

    fn push_unresolved(
        &mut self,
        from: usize,
        reference: Option<MethodRef>,
        offset: Option<u32>,
        reason: Unresolved,
    ) {
        if reason == Unresolved::Reflection {
            self.reflection = true;
        }
        self.unresolved_calls = self.unresolved_calls.saturating_add(1);
        self.edges.push(Edge {
            from,
            to: None,
            reference,
            offset,
            kind: EdgeKind::VirtualUnresolved(reason),
        });
    }

    fn add_site(
        &mut self,
        resolver: &Resolver<'_>,
        from: usize,
        site: &CallSite,
        depth: u32,
        limits: Limits,
        queue: &mut VecDeque<usize>,
    ) {
        let reference = match &site.target {
            CallTarget::Member(member) => Some(reference_of(member)),
            CallTarget::Dynamic { .. } => None,
        };
        match resolve(resolver, site) {
            Err(reason) => self.push_unresolved(from, reference, Some(site.offset), reason),
            Ok(targets) => {
                // Toutes les cibles, ou aucune : un site resolu dont une cible manque
                // affirmerait un ensemble faux (ADR-053, acceptance de C-07).
                let new = targets
                    .iter()
                    .filter(|(target, _)| !self.by_method.contains_key(target))
                    .count();
                if self.nodes.len() + new > limits.max_nodes {
                    self.truncated = true;
                    self.push_unresolved(from, reference, Some(site.offset), Unresolved::Truncated);
                    return;
                }
                self.resolved_calls = self.resolved_calls.saturating_add(1);
                for (target, resolution) in targets {
                    let to = match self.by_method.get(&target) {
                        Some(&known) => known,
                        None => {
                            let added = self.add_node(target, depth);
                            queue.push_back(added);
                            added
                        }
                    };
                    self.edges.push(Edge {
                        from,
                        to: Some(to),
                        reference: reference.clone(),
                        offset: Some(site.offset),
                        kind: EdgeKind::Resolved(resolution),
                    });
                }
            }
        }
    }

    /// Aretes vers les initialiseurs statiques que le noeud `from` peut declencher. Elles
    /// n'ont pas de position : ce ne sont pas des sites d'appel.
    fn add_initializers(
        &mut self,
        from: usize,
        initializers: Vec<MethodRef>,
        depth: u32,
        limits: Limits,
        queue: &mut VecDeque<usize>,
    ) {
        for target in initializers {
            let to = match self.by_method.get(&target) {
                Some(&known) => known,
                // Graphe tronque : l'unite entiere est alors inconnue.
                None if self.nodes.len() >= limits.max_nodes => {
                    self.truncated = true;
                    continue;
                }
                None => {
                    let added = self.add_node(target, depth);
                    queue.push_back(added);
                    added
                }
            };
            self.edges.push(Edge {
                from,
                to: Some(to),
                reference: None,
                offset: None,
                kind: EdgeKind::Resolved(Resolution::Initializer),
            });
        }
    }

    /// Fusionne une arete observee a l'execution (PARTIE 5.7, etape 6). Rend `false`
    /// si elle etait deja connue, ou si le plafond de noeuds l'empeche.
    pub fn add_observed(&mut self, from: &MethodRef, to: &MethodRef, limits: Limits) -> bool {
        let from_id = match self.by_method.get(from) {
            Some(&id) => id,
            None if self.nodes.len() >= limits.max_nodes => return false,
            None => self.add_node(from.clone(), 0),
        };
        let to_id = match self.by_method.get(to) {
            Some(&id) => id,
            None if self.nodes.len() >= limits.max_nodes => return false,
            None => {
                let depth = self.nodes[from_id].depth.saturating_add(1);
                let id = self.add_node(to.clone(), depth);
                self.nodes[id].external = true;
                id
            }
        };
        if self
            .edges
            .iter()
            .any(|edge| edge.from == from_id && edge.to == Some(to_id))
        {
            return false;
        }
        self.edges.push(Edge {
            from: from_id,
            to: Some(to_id),
            reference: None,
            offset: None,
            kind: EdgeKind::DynamicObserved,
        });
        self.mark_recursion();
        true
    }

    /// Noeuds, la racine en premier.
    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Aretes, dans l'ordre de leur decouverte.
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Noeud d'une methode.
    #[must_use]
    pub fn find(&self, method: &MethodRef) -> Option<&Node> {
        self.by_method.get(method).map(|&id| &self.nodes[id])
    }

    /// Aretes qui partent d'une methode.
    pub fn edges_from<'a>(&'a self, method: &MethodRef) -> impl Iterator<Item = &'a Edge> + 'a {
        let id = self.by_method.get(method).copied();
        self.edges.iter().filter(move |edge| Some(edge.from) == id)
    }

    /// `true` si une borne a arrete l'exploration (`DependencySet.truncated`, R-340).
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// `true` si des initialiseurs declenchables n'ont pas ete explores (ADR-114) :
    /// leurs verrous, variables de fil et effets sont a tenir pour possibles.
    #[must_use]
    pub fn initializers_unexplored(&self) -> bool {
        self.initializers_unexplored
    }

    /// `true` si un appel reflexif a ete rencontre.
    #[must_use]
    pub fn reflection(&self) -> bool {
        self.reflection
    }

    /// Sites d'appel resolus.
    #[must_use]
    pub fn resolved_calls(&self) -> u32 {
        self.resolved_calls
    }

    /// Sites d'appel non resolus, plus un par methode dont un initialiseur statique est
    /// illisible : ses dependances ne sont pas connues.
    #[must_use]
    pub fn unresolved_calls(&self) -> u32 {
        self.unresolved_calls
    }

    /// Part des sites d'appel non resolus, de 0 a 1 (`rfx.callgraph.unresolved_ratio`).
    #[must_use]
    pub fn unresolved_ratio(&self) -> f64 {
        let total = self.resolved_calls + self.unresolved_calls;
        if total == 0 {
            0.0
        } else {
            f64::from(self.unresolved_calls) / f64::from(total)
        }
    }

    /// Duree de la construction, en nanosecondes (`rfx.callgraph.build_ns`).
    #[must_use]
    pub fn build_ns(&self) -> u64 {
        self.build_ns
    }

    /// Marque les noeuds des cycles : composantes fortement connexes de plus d'un
    /// noeud, ou noeud qui s'appelle lui-meme (Tarjan, iteratif : aucune pile d'appels
    /// a la merci de la profondeur du graphe).
    fn mark_recursion(&mut self) {
        let count = self.nodes.len();
        let mut successors = vec![Vec::new(); count];
        for edge in &self.edges {
            if let Some(to) = edge.to {
                successors[edge.from].push(to);
                if edge.from == to {
                    self.nodes[to].recursive = true;
                }
            }
        }
        for component in strongly_connected(&successors) {
            if component.len() > 1 {
                for id in component {
                    self.nodes[id].recursive = true;
                }
            }
        }
    }
}

/// Classes que le code peut initialiser (JVMS §5.5) : `new`, `getstatic`, `putstatic`,
/// `invokestatic`, et les references de methode statique ou de constructeur d'un site
/// `LambdaMetafactory`, dont l'appel initialise la classe visee et dont les effets
/// comptent au site de creation.
fn initialized_classes<'a>(
    instructions: &'a [Instruction],
    sites: &'a [CallSite],
) -> impl Iterator<Item = &'a str> {
    let direct = instructions.iter().filter_map(|insn| match &insn.op {
        Op::New(class) => Some(class),
        Op::GetStatic(member) | Op::PutStatic(member) => Some(&member.owner),
        Op::Invoke {
            kind: InvokeKind::Static,
            target: CallTarget::Member(member),
            ..
        } => Some(&member.owner),
        _ => None,
    });
    let referenced = sites.iter().filter_map(|site| match &site.target {
        CallTarget::Dynamic {
            bootstrap,
            handle_arguments,
            ..
        } if is_lambda_factory(bootstrap) => handle_arguments
            .first()
            // invokeStatic, newInvokeSpecial.
            .filter(|implementation| matches!(implementation.kind, 6 | 8))
            .map(|implementation| &implementation.member.owner),
        _ => None,
    });
    direct
        .chain(referenced)
        .map(String::as_str)
        .filter(|class| !class.starts_with('['))
}

fn is_lambda_factory(bootstrap: &MethodHandleRef) -> bool {
    bootstrap.member.owner == LAMBDA_FACTORY
        && matches!(
            bootstrap.member.name.as_str(),
            "metafactory" | "altMetafactory"
        )
}

/// Classes deja initialisees, ou en cours d'initialisation, quand une methode de
/// `owner` s'execute : elle-meme et ses super-classes.
fn initialized_with<'a>(classes: &'a ClassIndex, owner: &'a str) -> HashSet<&'a str> {
    let mut out = HashSet::from([OBJECT]);
    let mut current = Some(owner);
    while let Some(name) = current {
        if !out.insert(name) {
            break;
        }
        current = classes
            .class(name)
            .and_then(|class| class.super_name.as_deref());
    }
    out
}

/// Initialiseurs statiques qu'une methode de `owner` peut executer : ceux des classes
/// que son code initialise, de leurs super-classes et de leurs super-interfaces, chacun
/// une fois. `None`, une fois au plus : une classe concernee n'est pas lisible, son
/// initialisation est inconnue. Surapproximation : la JVM n'initialise une
/// super-interface que si elle declare une methode par defaut, ou le champ accede.
fn initializers(
    classes: &ClassIndex,
    owner: &str,
    instructions: &[Instruction],
    sites: &[CallSite],
) -> Vec<Option<MethodRef>> {
    let mut pending: Vec<&str> = initialized_classes(instructions, sites).collect();
    if pending.is_empty() {
        return Vec::new();
    }
    pending.reverse();
    let mut seen = initialized_with(classes, owner);
    let mut found = Vec::new();
    let mut unreadable = false;
    while let Some(name) = pending.pop() {
        if !seen.insert(name) {
            continue;
        }
        let Some(class) = classes.class(name) else {
            unreadable = true;
            continue;
        };
        if class.method("<clinit>", "()V").is_some() {
            found.push(Some(MethodRef::new(name, "<clinit>", "()V")));
        }
        if !class.is_interface() {
            pending.extend(class.super_name.as_deref());
        }
        pending.extend(class.interfaces.iter().map(String::as_str));
    }
    if unreadable {
        found.push(None);
    }
    found
}

fn reference_of(member: &MemberRef) -> MethodRef {
    MethodRef::new(&member.owner, &member.name, &member.descriptor)
}

/// Resout un site d'appel en ses cibles.
fn resolve(
    resolver: &Resolver<'_>,
    site: &CallSite,
) -> Result<Vec<(MethodRef, Resolution)>, Unresolved> {
    let classes = resolver.classes;
    match (&site.target, site.kind) {
        (CallTarget::Member(member), InvokeKind::Static) => {
            Ok(vec![(static_target(classes, member)?, Resolution::Static)])
        }
        (CallTarget::Member(member), InvokeKind::Special) => Ok(vec![(
            special_target(classes, member)?,
            Resolution::Special,
        )]),
        (CallTarget::Member(member), _) => resolve_virtual(resolver, member),
        // Une constante dynamique execute une methode d'amorcage arbitraire, que le site
        // n'ecrit pas comme un appel : rien n'est affirme.
        (CallTarget::Dynamic { condy: true, .. }, _) => Err(Unresolved::Dynamic),
        (
            CallTarget::Dynamic {
                bootstrap,
                handle_arguments,
                ..
            },
            _,
        ) => {
            let lambda = is_lambda_factory(bootstrap);
            let Some(implementation) = handle_arguments.first().filter(|_| lambda) else {
                return Err(Unresolved::Dynamic);
            };
            match implementation.kind {
                // invokeStatic, invokeSpecial, newInvokeSpecial : cible sure, une fois
                // resolue comme l'appel qu'elle remplace.
                6 => Ok(vec![(
                    static_target(classes, &implementation.member)?,
                    Resolution::Lambda,
                )]),
                7 => Ok(vec![(
                    special_target(classes, &implementation.member)?,
                    Resolution::Lambda,
                )]),
                8 => Ok(vec![(
                    reference_of(&implementation.member),
                    Resolution::Lambda,
                )]),
                // invokeVirtual, invokeInterface : la cible depend du receveur.
                5 | 9 => resolve_virtual(resolver, &implementation.member),
                _ => Err(Unresolved::Dynamic),
            }
        }
    }
}

/// Methode designee par une reference, resolue comme la JVM (JVMS §5.4.3.3).
struct Declaration {
    /// La methode resolue.
    method: MethodRef,
    /// `true` si elle est abstraite.
    is_abstract: bool,
    /// `true` si elle vient d'une super-interface, non de la chaine des super-classes.
    from_interface: bool,
}

/// Resolution d'une reference de methode (JVMS §5.4.3.3) : la chaine des super-classes
/// d'abord, puis la methode maximalement specifique des super-interfaces. Une classe
/// inconnue sur le chemin, et rien n'est affirme : l'ancienne regle, qui retombait sur
/// la reference telle qu'ecrite, designait parfois une methode qui n'existe pas
/// (`super.m()` vers une methode par defaut, ADR-053).
///
/// `Ok(None)` : la methode n'existe nulle part.
fn declaration(
    classes: &ClassIndex,
    member: &MemberRef,
) -> Result<Option<Declaration>, Unresolved> {
    let named = |owner: &str| MethodRef::new(owner, &member.name, &member.descriptor);
    let mut chain = Vec::new();
    let mut current = Some(member.owner.as_str());
    while let Some(name) = current {
        let Some(class) = classes.class(name) else {
            // `java/lang/Object` decide sans son bytecode : ses methodes sont fixees.
            if name == OBJECT {
                let method = (member.name.as_str(), member.descriptor.as_str());
                if OBJECT_METHODS.contains(&method) || method == ("<init>", "()V") {
                    return Ok(Some(Declaration {
                        method: named(OBJECT),
                        is_abstract: false,
                        from_interface: false,
                    }));
                }
                break;
            }
            return Err(Unresolved::UnknownClass);
        };
        if let Some(method) = class.method(&member.name, &member.descriptor) {
            if side_conditional(method) {
                return Err(Unresolved::SideConditional);
            }
            return Ok(Some(Declaration {
                method: named(name),
                is_abstract: method.is_abstract(),
                from_interface: false,
            }));
        }
        chain.push(class);
        current = class.super_name.as_deref();
    }

    // Super-interfaces, transitivement : toutes doivent etre connues.
    let mut interfaces: Vec<&rfx_bytecode::ClassFile> = Vec::new();
    let mut pending: VecDeque<&str> = chain
        .iter()
        .flat_map(|class| class.interfaces.iter().map(String::as_str))
        .collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = pending.pop_front() {
        if !seen.insert(name) {
            continue;
        }
        let Some(iface) = classes.class(name) else {
            return Err(Unresolved::UnknownClass);
        };
        pending.extend(iface.interfaces.iter().map(String::as_str));
        interfaces.push(iface);
    }
    let candidates: Vec<&rfx_bytecode::ClassFile> = interfaces
        .iter()
        .copied()
        .filter(|iface| {
            iface
                .method(&member.name, &member.descriptor)
                .is_some_and(|m| !m.is_static() && !m.is_private())
        })
        .collect();
    // Maximalement specifiques : aucune autre candidate n'en herite.
    let inherits = |sub: &rfx_bytecode::ClassFile, sup: &str| -> bool {
        let mut stack: Vec<&str> = sub.interfaces.iter().map(String::as_str).collect();
        let mut visited = std::collections::HashSet::new();
        while let Some(name) = stack.pop() {
            if name == sup {
                return true;
            }
            if visited.insert(name) {
                if let Some(next) = classes.get(name) {
                    stack.extend(next.interfaces.iter().map(String::as_str));
                }
            }
        }
        false
    };
    let maximal: Vec<&rfx_bytecode::ClassFile> = candidates
        .iter()
        .copied()
        .filter(|c| {
            !candidates
                .iter()
                .any(|o| o.name != c.name && inherits(o, &c.name))
        })
        .collect();
    let concrete: Vec<&rfx_bytecode::ClassFile> = maximal
        .iter()
        .copied()
        .filter(|iface| {
            iface
                .method(&member.name, &member.descriptor)
                .is_some_and(|m| !m.is_abstract())
        })
        .collect();
    if concrete.iter().any(|iface| {
        iface
            .method(&member.name, &member.descriptor)
            .is_some_and(side_conditional)
    }) {
        return Err(Unresolved::SideConditional);
    }
    match (concrete.as_slice(), maximal.first()) {
        ([one], _) => Ok(Some(Declaration {
            method: named(&one.name),
            is_abstract: false,
            from_interface: true,
        })),
        ([], Some(abstract_one)) => Ok(Some(Declaration {
            method: named(&abstract_one.name),
            is_abstract: true,
            from_interface: true,
        })),
        ([], None) => Ok(None),
        _ => Err(Unresolved::Ambiguous),
    }
}

/// Cible d'un `invokestatic` : une methode de la chaine des super-classes ; une methode
/// d'interface heritee ne peut pas etre statique.
fn static_target(classes: &ClassIndex, member: &MemberRef) -> Result<MethodRef, Unresolved> {
    match declaration(classes, member)? {
        Some(found) if !found.from_interface => Ok(found.method),
        _ => Err(Unresolved::NoImplementation),
    }
}

/// Cible d'un `invokespecial` (constructeur, methode privee, `super`) : la methode
/// resolue, concrete, eventuellement methode par defaut d'une interface.
fn special_target(classes: &ClassIndex, member: &MemberRef) -> Result<MethodRef, Unresolved> {
    match declaration(classes, member)? {
        Some(found) if !found.is_abstract => Ok(found.method),
        _ => Err(Unresolved::NoImplementation),
    }
}

fn resolve_virtual(
    resolver: &Resolver<'_>,
    member: &MemberRef,
) -> Result<Vec<(MethodRef, Resolution)>, Unresolved> {
    let classes = resolver.classes;
    if REFLECTIVE.contains(&(member.owner.as_str(), member.name.as_str())) {
        return Err(Unresolved::Reflection);
    }
    // Par `java/lang/Object`, toute classe de l'installation est un receveur, et ces
    // methodes y sont redefinies bien plus de MAX_POLYMORPHIC_TARGETS fois : java.base
    // du JDK 17 en declare a lui seul 682 `toString`, 362 `equals`, 360 `hashCode`,
    // 137 `clone` et 6 `finalize`. Megamorphe, sans enumerer un sous-arbre qui est
    // l'installation entiere : mesure sur les classes du jeu, ces enumerations faisaient
    // les deux tiers du cout d'un graphe (ADR-052).
    if member.owner == OBJECT
        && OBJECT_OVERRIDABLE.contains(&(member.name.as_str(), member.descriptor.as_str()))
    {
        return Err(Unresolved::Megamorphic);
    }
    let Some(owner) = classes.class(&member.owner) else {
        // Absente, ou demandee : dans les deux cas, rien n'est affirme a ce tour.
        return Err(Unresolved::UnknownClass);
    };

    // Cible qui ne peut pas etre redefinie : classe finale, methode privee ou finale.
    let declared = declaration(classes, member)?.map(|found| found.method);
    let fixed_method = declared.as_ref().filter(|declared| {
        classes
            .class(&declared.owner)
            .and_then(|class| class.method(&declared.name, &declared.descriptor))
            .is_some_and(|method| method.is_private() || method.is_final())
    });
    if owner.is_final() || fixed_method.is_some() {
        let receiver = match fixed_method {
            Some(declared) if !owner.is_final() => declared.owner.as_str(),
            _ => member.owner.as_str(),
        };
        return match classes.select(receiver, &member.name, &member.descriptor) {
            Selection::Found(target) => Ok(vec![(target, Resolution::Exact)]),
            Selection::Missing => Err(Unresolved::NoImplementation),
            Selection::Unknown | Selection::Pending => Err(Unresolved::UnknownClass),
            Selection::Ambiguous => Err(Unresolved::Ambiguous),
            Selection::SideConditional => Err(Unresolved::SideConditional),
        };
    }

    if owner.is_interface() {
        return Err(Unresolved::OpenInterface);
    }
    if classes.is_open_world() {
        // Monde ouvert (ADR-077) : une classe definie a l'execution peut etendre celle-ci
        // et redefinir la methode. Enumerer les sous-classes connues affirmerait un
        // ensemble de cibles que rien ne garantit complet.
        return Err(Unresolved::OpenClass);
    }

    let receivers = resolver
        .concrete_subtypes(&member.owner)
        .ok_or(Unresolved::UnknownClass)?;
    let mut targets: Vec<MethodRef> = Vec::new();
    let mut pending = false;
    let mut asked = 0;
    for &receiver in receivers.iter() {
        if classes.get(receiver).is_none() {
            if !classes.is_fetchable(receiver) {
                // Sous-classe concrete dont le bytecode ne sera jamais fourni (cible de
                // mixin) : sa cible est inconnue, l'appel aussi.
                return Err(Unresolved::UnknownClass);
            }
            // Pas plus de quelques demandes par site et par tour : une classe aux
            // milliers de sous-classes se revele megamorphe bien avant.
            if asked < MAX_REQUESTS_PER_SITE {
                classes.request(receiver);
                asked += 1;
            }
            pending = true;
            continue;
        }
        match classes.select(receiver, &member.name, &member.descriptor) {
            Selection::Found(target) => {
                if overrides_in_doubt(classes, declared.as_ref(), &target) {
                    return Err(Unresolved::PackagePrivate);
                }
                if !targets.contains(&target) {
                    targets.push(target);
                }
                // Des receveurs encore inconnus ne peuvent qu'ajouter des cibles :
                // au-dela du seuil, la conclusion est deja sure.
                if targets.len() > MAX_POLYMORPHIC_TARGETS {
                    return Err(Unresolved::Megamorphic);
                }
            }
            // Ce receveur leverait AbstractMethodError : il n'apporte pas de cible.
            Selection::Missing => {}
            Selection::Pending => pending = true,
            Selection::Unknown => return Err(Unresolved::UnknownClass),
            Selection::Ambiguous => return Err(Unresolved::Ambiguous),
            Selection::SideConditional => return Err(Unresolved::SideConditional),
        }
    }
    if pending {
        return Err(Unresolved::UnknownClass);
    }
    targets.sort();
    match targets.len() {
        0 => Err(Unresolved::NoImplementation),
        1 => Ok(vec![(targets.remove(0), Resolution::Monomorphic)]),
        n if n <= MAX_POLYMORPHIC_TARGETS => Ok(targets
            .into_iter()
            .map(|target| (target, Resolution::Polymorphic))
            .collect()),
        _ => Err(Unresolved::Megamorphic),
    }
}

/// `true` si `target`, trouvee pour un receveur, ne redefinit peut-etre pas la methode
/// resolue `declared` : celle-ci est de paquet, et `target` est d'un autre paquet. La
/// JVM executerait alors la methode resolue, ou une redefinition transitive que la
/// regle n'essaie pas de reconstituer (JVMS §5.4.5, ADR-059). Les methodes de
/// `java/lang/Object` sont publiques ou protegees.
fn overrides_in_doubt(
    classes: &ClassIndex,
    declared: Option<&MethodRef>,
    target: &MethodRef,
) -> bool {
    let Some(declared) = declared else {
        return false;
    };
    if declared.owner == target.owner || declared.owner == OBJECT {
        return false;
    }
    let package_private = classes
        .get(&declared.owner)
        .and_then(|class| class.method(&declared.name, &declared.descriptor))
        .is_none_or(|method| {
            method.access & (access::PUBLIC | access::PROTECTED | access::PRIVATE) == 0
        });
    package_private && package_of(&declared.owner) != package_of(&target.owner)
}

/// Paquet d'un nom interne de classe (`a/b/C` -> `a/b`).
fn package_of(class: &str) -> &str {
    class.rfind('/').map_or("", |at| &class[..at])
}

/// Composantes fortement connexes (Tarjan, version iterative).
fn strongly_connected(successors: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const UNVISITED: usize = usize::MAX;
    let count = successors.len();
    let mut index = vec![UNVISITED; count];
    let mut lowlink = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut components = Vec::new();
    let mut next = 0;
    for start in 0..count {
        if index[start] != UNVISITED {
            continue;
        }
        // (noeud, prochain successeur a visiter)
        let mut work = vec![(start, 0_usize)];
        index[start] = next;
        lowlink[start] = next;
        next += 1;
        stack.push(start);
        on_stack[start] = true;
        while let Some(&(node, child)) = work.last() {
            if let Some(&succ) = successors[node].get(child) {
                if let Some(top) = work.last_mut() {
                    top.1 += 1;
                }
                if index[succ] == UNVISITED {
                    index[succ] = next;
                    lowlink[succ] = next;
                    next += 1;
                    stack.push(succ);
                    on_stack[succ] = true;
                    work.push((succ, 0));
                } else if on_stack[succ] {
                    lowlink[node] = lowlink[node].min(index[succ]);
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                lowlink[parent] = lowlink[parent].min(lowlink[node]);
            }
            if lowlink[node] == index[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                components.push(component);
            }
        }
    }
    components
}

#[cfg(test)]
mod tests {
    use super::strongly_connected;

    #[test]
    fn tarjan_finds_cycles_and_singletons() {
        // 0 -> 1 -> 2 -> 0 ; 2 -> 3 ; 3 seul.
        let successors = vec![vec![1], vec![2], vec![0, 3], vec![]];
        let mut components: Vec<Vec<usize>> = strongly_connected(&successors)
            .into_iter()
            .map(|mut c| {
                c.sort_unstable();
                c
            })
            .collect();
        components.sort();
        assert_eq!(components, vec![vec![0, 1, 2], vec![3]]);
    }

    #[test]
    fn a_long_chain_does_not_exhaust_the_stack() {
        let successors: Vec<Vec<usize>> = (0..200_000)
            .map(|n| if n + 1 < 200_000 { vec![n + 1] } else { vec![] })
            .collect();
        assert_eq!(strongly_connected(&successors).len(), 200_000);
    }
}
