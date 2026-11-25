# CMD

```mermaid
graph TD;
    main.main-->utils.load_nodes;
    main.main-->brain.run_node_loop;
    main.main-->brain.run_stdin_router;
    main.main-->network.server;
    main.main-->network.node_client;




    brain.run_node_loop-->utils.load_nodes;
    brain.run_node_loop-->utils.get_node_details;
    brain.run_node_loop-->utils.load_remote;

    brain.run_node_loop-->NodeMessage.Input;
    NodeMessage.Input-->secure.check_for_secrets;

    NodeMessage.Input-->utils.llm_call;
    NodeMessage.Input-->utils.local_llm_call;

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
