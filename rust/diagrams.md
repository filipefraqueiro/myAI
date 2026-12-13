# CMD

```mermaid
graph TD;
    main.main-->utils.load_nodes;
    main.main-->brain.run_node_loop;
    main.main-->network.server;
    main.main-->network.node_client;
    main.main-->brain.run_stdin_router;

    brain.run_node_loop-->utils.get_node_details;
    brain.run_node_loop-->utils.load_remote;
    brain.run_node_loop-->brain.run_node_schedules;


    brain.run_node_loop-->NodeMessage.Input;
    NodeMessage.Input-->secure.check_for_secrets;
    secure.check_for_secrets-->utils.llm_call;
    secure.check_for_secrets-->utils.local_llm_call;



    utils.llm_call-->md_requests.make_request;

```


## outputs

```mermaid
graph TD;
    nodes-->local;
    nodes-->remote;
    local-->cmd;
    local-->flutter;
    cmd-->println;
    flutter-->emit;
    remote-->socket;
```
