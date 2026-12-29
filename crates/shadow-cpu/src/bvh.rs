//! Deterministic 3D AABB slab tests and flat binary Bounding Volume Hierarchy (BVH)
//! accelerating ray-vs-obstacle queries across `PreparedScene` without altering `f64` physics.

use crate::scene::PreparedObstacle;
use opensun_geometry::{Prism, RayHit, RoofMesh, Vec3, ray_vs_prism, ray_vs_roof_mesh};

/// Outward AABB safety margin (`1e-6 m` >> `EPS_LENGTH = 1e-9 m`) ensuring grazing/boundary
/// rays accepted by `ray_vs_prism` or `ray_vs_roof_mesh` are never rejected by a bounding box.
const AABB_PAD_M: f64 = 1e-6;
const PARALLEL_RAY_EPS: f64 = 1e-15;
const MAX_LEAF_OBSTACLES: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Aabb3 {
    pub min_e: f64,
    pub max_e: f64,
    pub min_n: f64,
    pub max_n: f64,
    pub min_u: f64,
    pub max_u: f64,
}

impl Aabb3 {
    fn empty() -> Self {
        Self {
            min_e: f64::INFINITY,
            max_e: f64::NEG_INFINITY,
            min_n: f64::INFINITY,
            max_n: f64::NEG_INFINITY,
            min_u: f64::INFINITY,
            max_u: f64::NEG_INFINITY,
        }
    }

    fn is_valid(&self) -> bool {
        self.min_e <= self.max_e && self.min_n <= self.max_n && self.min_u <= self.max_u
    }

    fn union(self, other: Self) -> Self {
        Self {
            min_e: self.min_e.min(other.min_e),
            max_e: self.max_e.max(other.max_e),
            min_n: self.min_n.min(other.min_n),
            max_n: self.max_n.max(other.max_n),
            min_u: self.min_u.min(other.min_u),
            max_u: self.max_u.max(other.max_u),
        }
    }

    fn pad(self, pad: f64) -> Self {
        Self {
            min_e: self.min_e - pad,
            max_e: self.max_e + pad,
            min_n: self.min_n - pad,
            max_n: self.max_n + pad,
            min_u: self.min_u - pad,
            max_u: self.max_u + pad,
        }
    }

    fn from_prism(prism: &Prism) -> Option<Self> {
        let mut b = Self::empty();
        for v in &prism.footprint.outer {
            b.min_e = b.min_e.min(v.e);
            b.max_e = b.max_e.max(v.e);
            b.min_n = b.min_n.min(v.n);
            b.max_n = b.max_n.max(v.n);
        }
        if b.min_e > b.max_e {
            return None;
        }
        b.min_u = prism.base_height.min(prism.roof_height);
        b.max_u = prism.base_height.max(prism.roof_height);
        Some(b.pad(AABB_PAD_M))
    }

    fn from_roof_mesh(mesh: &RoofMesh, eaves_u: f64) -> Option<Self> {
        let mut b = Self::empty();
        for tri in &mesh.triangles {
            for v in [tri.a, tri.b, tri.c] {
                b.min_e = b.min_e.min(v.e);
                b.max_e = b.max_e.max(v.e);
                b.min_n = b.min_n.min(v.n);
                b.max_n = b.max_n.max(v.n);
                b.min_u = b.min_u.min(v.u);
                b.max_u = b.max_u.max(v.u);
            }
        }
        for &(va, vb) in &mesh.edges_3d {
            for v in [va, vb] {
                b.min_e = b.min_e.min(v.e);
                b.max_e = b.max_e.max(v.e);
                b.min_n = b.min_n.min(v.n);
                b.max_n = b.max_n.max(v.n);
                b.min_u = b.min_u.min(v.u).min(eaves_u);
                b.max_u = b.max_u.max(v.u).max(eaves_u);
            }
        }
        b.is_valid().then(|| b.pad(AABB_PAD_M))
    }
}

/// Precomputed ray reciprocals for NaN-free IEEE-754 3D AABB slab intersection.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RayAccel {
    pub origin: Vec3,
    pub dir: Vec3,
    inv_e: f64,
    inv_n: f64,
    inv_u: f64,
    parallel_e: bool,
    parallel_n: bool,
    parallel_u: bool,
}

impl RayAccel {
    #[inline]
    pub(crate) fn new(origin: Vec3, dir: Vec3) -> Self {
        let parallel_e = dir.e.abs() < PARALLEL_RAY_EPS;
        let parallel_n = dir.n.abs() < PARALLEL_RAY_EPS;
        let parallel_u = dir.u.abs() < PARALLEL_RAY_EPS;
        Self {
            origin,
            dir,
            inv_e: if parallel_e { 0.0 } else { 1.0 / dir.e },
            inv_n: if parallel_n { 0.0 } else { 1.0 / dir.n },
            inv_u: if parallel_u { 0.0 } else { 1.0 / dir.u },
            parallel_e,
            parallel_n,
            parallel_u,
        }
    }

    #[inline]
    pub(crate) fn hits_aabb(&self, b: &Aabb3) -> bool {
        if self.dir.u >= 0.0 && self.origin.u > b.max_u {
            return false;
        }
        if self.dir.u <= 0.0 && self.origin.u < b.min_u {
            return false;
        }

        let mut t_min = 0.0_f64;
        let mut t_max = f64::INFINITY;

        if self.parallel_e {
            if self.origin.e < b.min_e || self.origin.e > b.max_e {
                return false;
            }
        } else {
            let t1 = (b.min_e - self.origin.e) * self.inv_e;
            let t2 = (b.max_e - self.origin.e) * self.inv_e;
            let (near, far) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
            if near > t_min {
                t_min = near;
            }
            if far < t_max {
                t_max = far;
            }
            if t_min > t_max {
                return false;
            }
        }

        if self.parallel_n {
            if self.origin.n < b.min_n || self.origin.n > b.max_n {
                return false;
            }
        } else {
            let t1 = (b.min_n - self.origin.n) * self.inv_n;
            let t2 = (b.max_n - self.origin.n) * self.inv_n;
            let (near, far) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
            if near > t_min {
                t_min = near;
            }
            if far < t_max {
                t_max = far;
            }
            if t_min > t_max {
                return false;
            }
        }

        if self.parallel_u {
            if self.origin.u < b.min_u || self.origin.u > b.max_u {
                return false;
            }
        } else {
            let t1 = (b.min_u - self.origin.u) * self.inv_u;
            let t2 = (b.max_u - self.origin.u) * self.inv_u;
            let (near, far) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
            if near > t_min {
                t_min = near;
            }
            if far < t_max {
                t_max = far;
            }
            if t_min > t_max {
                return false;
            }
        }

        true
    }
}

#[derive(Debug, Clone)]
struct ObstacleBound {
    obstacle_idx: usize,
    aabb: Aabb3,
    centroid_e: f64,
    centroid_n: f64,
    prism_aabbs: Vec<Option<Aabb3>>,
    roof_aabb: Option<Aabb3>,
}

impl ObstacleBound {
    fn from_obstacle(obstacle_idx: usize, obs: &PreparedObstacle) -> Option<Self> {
        let mut total = Aabb3::empty();
        let mut prism_aabbs = Vec::with_capacity(obs.prisms.len());
        for p in &obs.prisms {
            let pb = Aabb3::from_prism(p);
            if let Some(box3) = pb {
                total = total.union(box3);
            }
            prism_aabbs.push(pb);
        }
        let roof_aabb = obs
            .roof_mesh
            .as_ref()
            .and_then(|(mesh, eaves_u)| Aabb3::from_roof_mesh(mesh, *eaves_u));
        if let Some(rb) = roof_aabb {
            total = total.union(rb);
        }
        if !total.is_valid() {
            return None;
        }
        Some(Self {
            obstacle_idx,
            aabb: total,
            centroid_e: 0.5 * (total.min_e + total.max_e),
            centroid_n: 0.5 * (total.min_n + total.max_n),
            prism_aabbs,
            roof_aabb,
        })
    }

    #[inline]
    fn hits_obstacle(&self, obstacles: &[PreparedObstacle], ray: &RayAccel) -> bool {
        if !ray.hits_aabb(&self.aabb) {
            return false;
        }
        let obs = &obstacles[self.obstacle_idx];
        for (prism, pb) in obs.prisms.iter().zip(&self.prism_aabbs) {
            if pb.as_ref().is_some_and(|box3| ray.hits_aabb(box3))
                && matches!(ray_vs_prism(ray.origin, ray.dir, prism), RayHit::Hit { .. })
            {
                return true;
            }
        }
        if let (Some((mesh, eaves_u)), Some(rb)) = (&obs.roof_mesh, &self.roof_aabb)
            && ray.hits_aabb(rb)
            && matches!(
                ray_vs_roof_mesh(ray.origin, ray.dir, mesh, *eaves_u),
                RayHit::Hit { .. }
            )
        {
            return true;
        }
        false
    }
}

#[derive(Debug, Clone, Copy)]
enum BvhNodeKind {
    Leaf { start: u32, count: u32 },
    Internal { left: u32, right: u32 },
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    aabb: Aabb3,
    min_obstacle_idx: usize,
    kind: BvhNodeKind,
}

#[derive(Debug, Clone)]
pub(crate) struct ObstacleBvh {
    nodes: Vec<BvhNode>,
    items: Vec<ObstacleBound>,
}

impl ObstacleBvh {
    pub(crate) fn build(obstacles: &[PreparedObstacle]) -> Self {
        let mut items: Vec<ObstacleBound> = obstacles
            .iter()
            .enumerate()
            .filter_map(|(i, o)| ObstacleBound::from_obstacle(i, o))
            .collect();
        if items.is_empty() {
            return Self {
                nodes: Vec::new(),
                items,
            };
        }
        let mut nodes = Vec::with_capacity(items.len() * 2);
        let len = items.len();
        Self::build_range(&mut items, 0, len, &mut nodes);
        Self { nodes, items }
    }

    fn build_range(
        items: &mut [ObstacleBound],
        start: usize,
        end: usize,
        nodes: &mut Vec<BvhNode>,
    ) -> u32 {
        let slice = &items[start..end];
        let mut aabb = Aabb3::empty();
        let mut min_ce = f64::INFINITY;
        let mut max_ce = f64::NEG_INFINITY;
        let mut min_cn = f64::INFINITY;
        let mut max_cn = f64::NEG_INFINITY;
        let mut min_obstacle_idx = usize::MAX;
        for item in slice {
            aabb = aabb.union(item.aabb);
            min_ce = min_ce.min(item.centroid_e);
            max_ce = max_ce.max(item.centroid_e);
            min_cn = min_cn.min(item.centroid_n);
            max_cn = max_cn.max(item.centroid_n);
            min_obstacle_idx = min_obstacle_idx.min(item.obstacle_idx);
        }

        let node_idx = nodes.len() as u32;
        nodes.push(BvhNode {
            aabb,
            min_obstacle_idx,
            kind: BvhNodeKind::Leaf { start: 0, count: 0 },
        });

        let count = end - start;
        if count <= MAX_LEAF_OBSTACLES {
            items[start..end].sort_by_key(|it| it.obstacle_idx);
            nodes[node_idx as usize].kind = BvhNodeKind::Leaf {
                start: start as u32,
                count: count as u32,
            };
            return node_idx;
        }

        let split_e = (max_ce - min_ce) >= (max_cn - min_cn);
        items[start..end].sort_by(|a, b| {
            let ca = if split_e { a.centroid_e } else { a.centroid_n };
            let cb = if split_e { b.centroid_e } else { b.centroid_n };
            ca.total_cmp(&cb)
                .then_with(|| a.obstacle_idx.cmp(&b.obstacle_idx))
        });

        let mid = start + count / 2;
        let c0 = Self::build_range(items, start, mid, nodes);
        let c1 = Self::build_range(items, mid, end, nodes);
        // Visit subtree with smaller min_obstacle_idx first so first_hit prunes early.
        let (left, right) =
            if nodes[c0 as usize].min_obstacle_idx <= nodes[c1 as usize].min_obstacle_idx {
                (c0, c1)
            } else {
                (c1, c0)
            };
        nodes[node_idx as usize].kind = BvhNodeKind::Internal { left, right };
        node_idx
    }

    /// True if any obstacle in the BVH blocks `ray` (short-circuits on first hit).
    #[inline]
    pub(crate) fn any_hit(&self, obstacles: &[PreparedObstacle], ray: &RayAccel) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let mut stack = [0_u32; 64];
        let mut sp = 1_usize;
        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !ray.hits_aabb(&node.aabb) {
                continue;
            }
            match node.kind {
                BvhNodeKind::Leaf { start, count } => {
                    let s = start as usize;
                    let e = s + (count as usize);
                    for item in &self.items[s..e] {
                        if item.hits_obstacle(obstacles, ray) {
                            return true;
                        }
                    }
                }
                BvhNodeKind::Internal { left, right } => {
                    if sp + 2 <= stack.len() {
                        stack[sp] = right;
                        stack[sp + 1] = left;
                        sp += 2;
                    }
                }
            }
        }
        false
    }

    /// Lowest `obstacle_idx` in `obstacles` hit by `ray` (matches linear scan order identically).
    #[inline]
    pub(crate) fn first_index_hit(
        &self,
        obstacles: &[PreparedObstacle],
        ray: &RayAccel,
    ) -> Option<usize> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best_idx = usize::MAX;
        let mut stack = [0_u32; 64];
        let mut sp = 1_usize;
        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if node.min_obstacle_idx >= best_idx || !ray.hits_aabb(&node.aabb) {
                continue;
            }
            match node.kind {
                BvhNodeKind::Leaf { start, count } => {
                    let s = start as usize;
                    let e = s + (count as usize);
                    for item in &self.items[s..e] {
                        if item.obstacle_idx >= best_idx {
                            break;
                        }
                        if item.hits_obstacle(obstacles, ray) {
                            best_idx = item.obstacle_idx;
                            break;
                        }
                    }
                }
                BvhNodeKind::Internal { left, right } => {
                    if sp + 2 <= stack.len() {
                        if self.nodes[right as usize].min_obstacle_idx < best_idx {
                            stack[sp] = right;
                            sp += 1;
                        }
                        if self.nodes[left as usize].min_obstacle_idx < best_idx {
                            stack[sp] = left;
                            sp += 1;
                        }
                    }
                }
            }
        }
        (best_idx != usize::MAX).then_some(best_idx)
    }

    /// Append all hit `obstacle_idx`s in ascending `obstacles` slice order.
    #[inline]
    pub(crate) fn collect_hits(
        &self,
        obstacles: &[PreparedObstacle],
        ray: &RayAccel,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0_u32; 64];
        let mut sp = 1_usize;
        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !ray.hits_aabb(&node.aabb) {
                continue;
            }
            match node.kind {
                BvhNodeKind::Leaf { start, count } => {
                    let s = start as usize;
                    let e = s + (count as usize);
                    for item in &self.items[s..e] {
                        if item.hits_obstacle(obstacles, ray) {
                            out.push(item.obstacle_idx);
                        }
                    }
                }
                BvhNodeKind::Internal { left, right } => {
                    if sp + 2 <= stack.len() {
                        stack[sp] = right;
                        stack[sp + 1] = left;
                        sp += 2;
                    }
                }
            }
        }
        if out.len() > 1 {
            out.sort_unstable();
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SceneAccel {
    pub buildings: ObstacleBvh,
    pub vegetation: ObstacleBvh,
}

impl SceneAccel {
    pub(crate) fn build(buildings: &[PreparedObstacle], vegetation: &[PreparedObstacle]) -> Self {
        Self {
            buildings: ObstacleBvh::build(buildings),
            vegetation: ObstacleBvh::build(vegetation),
        }
    }
}
