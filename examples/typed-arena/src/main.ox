use crate::arena::Arena;
use crate::arena::Handle;
use crate::arena::empty;
use crate::arena::get;
use crate::arena::new;
use crate::arena::same;
use crate::arena::try_insert;
use crate::types::option::Option;
use crate::types::result::Result;

#[derive(Copy)]
struct Node { score: i32, left: Handle, right: Handle }

fn sum(tree: &Arena<Node>, link: Handle) -> i32 {
    match get(&*tree, link) {
        Option::None => { return 0; },
        Option::Some(node) => {
            let Node { score, left, right } = node;
            return score + sum(&*tree, left) + sum(&*tree, right);
        },
    }
}

fn insert(tree: &mut Arena<Node>, score: i32, left: Handle, right: Handle) -> Handle {
    let node = Node { score: score, left: left, right: right };
    match try_insert(&mut *tree, node) {
        Result::Ok(link) => { return link; },
        Result::Err(error) => { return empty(); },
    }
}

fn main() -> i32 {
    let mut tree = new::<Node>();
    let left = insert(&mut tree, 20, empty(), empty());
    let right = insert(&mut tree, 21, empty(), empty());
    if same(left, empty()) || same(right, empty()) { return -1; }
    let root = insert(&mut tree, 1, left, right);
    if same(root, empty()) { return -1; }
    return sum(&tree, root);
}
