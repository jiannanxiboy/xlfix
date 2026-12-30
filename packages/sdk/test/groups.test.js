import assert from "node:assert/strict";
import test from "node:test";
import {groupActions} from "../dist/index.js";

const rule = {id:"compact-links", optional:false, granularity:"part"};
const action = {rule:rule.id, risk:"review", scope:"optimize", requires_confirmation:false,
  count:2, goals:["startup","size"], object:"same", id:"example"};

test("grouping scales by decision, keeps exact actions and counts once per action", () => {
  const actions = Array.from({length:1000}, (_,i) =>
    Object.freeze({...action, object:String(i), id:"id-"+i, count:i+1}));
  const [g] = groupActions(Object.freeze(actions), [rule]);
  assert.equal(g.actions.length, 1000);
  assert.equal(g.count, 500500);
  assert.equal(g.optional, false);
  assert.equal(g.granularity, "part");
  g.actions.forEach((a,i) => assert.equal(a, actions[i]));
});

test("identical objects and localized prose never combine different decisions", () => {
  const groups = groupActions([action, {...action, rule:"link-title"},
    {...action, risk:"lossy", requires_confirmation:true}, {...action, scope:"repair"},
    {...action, requires_confirmation:true}], [rule]);
  assert.equal(groups.length, 5);
  assert.equal(groups[1].optional, true);
  assert.equal(groups[2].requires_confirmation, true);
  assert.deepEqual(groupActions([], []), []);
});
