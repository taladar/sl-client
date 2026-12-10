// probe: events/changed-deed
// script: Child
// prim: B
// order: 1
// distance: 2
// drive: none
//
// The deeded object's child prim, two metres east of prim A (see the Relay).
// It says on channel -7382 that it is there (with its owner and its object's
// group, so that a reset after the deed shows), answers "who" from -7381 with
// its key, says there every `changed` event it gets with the owner it then
// has, and on "report" its owner, its group and its permissions.
integer TO = -7381;
integer FROM = -7382;

key group()
{
    return llList2Key(llGetObjectDetails(llGetKey(), [OBJECT_GROUP]), 0);
}

default
{
    state_entry()
    {
        llListen(TO, "", NULL_KEY, "");
        llRegionSay(FROM, "hello B " + (string)llGetOwner() + " " + (string)group());
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == "who")
        {
            llRegionSay(FROM, "key B " + (string)llGetKey());
        }
        else if (message == "report")
        {
            llRegionSay(FROM, "state B " + (string)llGetOwner() + " " + (string)group() + " "
                + (string)llGetPermissions() + " " + (string)llGetPermissionsKey());
        }
    }

    changed(integer change)
    {
        llRegionSay(FROM, "changed B " + (string)change + " " + (string)llGetOwner() + " "
            + (string)group());
    }
}
